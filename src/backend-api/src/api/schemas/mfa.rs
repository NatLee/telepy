//! 兩步驟驗證：TOTP、passkey、復原碼，以及 step-up（`api::step_up`）。
//! Two-factor sign-in: TOTP, passkeys, recovery codes, and step-up (`api::step_up`).

use super::*;

#[derive(ToSchema)]
pub struct TokenPair {
    pub refresh_token: String,
    pub access_token: String,
}

// ---------------------------------------------------------------- two-factor

#[derive(ToSchema)]
pub struct MfaTokenRequest {
    pub mfa_token: String,
}

#[derive(ToSchema)]
pub struct MfaVerifyRequest {
    pub mfa_token: String,
    #[schema(example = "totp")]
    pub method: String,
    pub code: Option<String>,
    pub challenge_id: Option<String>,
    #[schema(value_type = Option<Object>)]
    pub credential: Option<serde_json::Value>,
}

#[derive(ToSchema)]
pub struct ReauthRequest {
    /// Required when the account already has a second factor
    pub reauth: Option<MfaProof>,
}

/// 加一個「以後證明是你」的東西之前（`api::first_proof`）。/ Before something is added that proves it's you from then on (`api::first_proof`).
#[derive(ToSchema)]
pub struct ProofRequest {
    /// Required when the account already has a second factor
    pub reauth: Option<MfaProof>,
    /// Your Telepy password. Required when the account has one and no second factor yet, unless Google or single
    /// sign-on said it's you in the last 15 minutes: when you signed in through it, or when asked again since
    /// (`POST /api/auth/google/confirm`, `POST /api/auth/oidc/links/{id}/confirm`)
    pub password: Option<String>,
}

/// 15 分鐘、只屬於這個瀏覽器的 step-up token。/ A 15-minute, browser-bound step-up token.
#[derive(ToSchema)]
pub struct StepUpGrant {
    #[schema(example = "tps_9f2c…")]
    pub token: String,
    pub until: String,
    pub window_secs: i64,
}

/// 開關隧道的 step-up；關掉要 `reauth`。/ Turn a tunnel's step-up on or off; turning it off needs `reauth`.
#[derive(ToSchema)]
pub struct StepUpSetting {
    pub required: bool,
    pub reauth: Option<MfaProof>,
}

#[derive(ToSchema)]
pub struct PasskeyOptions {
    pub challenge_id: String,
    /// PublicKeyCredentialCreationOptions / RequestOptions (JSON, base64url binary fields) for the browser
    #[serde(rename = "publicKey")]
    #[schema(value_type = Object)]
    pub public_key: serde_json::Value,
    #[schema(example = "conditional")]
    pub mediation: Option<String>,
}

#[derive(ToSchema)]
pub struct PasskeyCredentialRequest {
    pub challenge_id: String,
    #[schema(value_type = Object)]
    pub credential: serde_json::Value,
}

#[derive(ToSchema)]
pub struct PasskeyRegisterRequest {
    pub challenge_id: String,
    #[schema(example = "MacBook Touch ID")]
    pub name: Option<String>,
    /// PublicKeyCredential JSON from navigator.credentials.create()
    #[schema(value_type = Object)]
    pub credential: serde_json::Value,
}

#[derive(ToSchema)]
pub struct PasskeyInfo {
    pub id: i64,
    pub name: String,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

#[derive(ToSchema)]
pub struct PasskeyRename {
    pub name: String,
}

#[derive(ToSchema)]
pub struct PasskeyRegistered {
    pub passkey: PasskeyInfo,
    pub recovery_codes: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub struct MfaStatus {
    pub mfa_enabled: bool,
    pub methods: Vec<String>,
    pub totp_enabled: bool,
    pub totp_enabled_at: Option<String>,
    pub passkeys: Vec<PasskeyInfo>,
    pub recovery_codes_remaining: i64,
}

#[derive(ToSchema)]
pub struct TotpSetup {
    /// Base32 secret for manual entry
    pub secret: String,
    #[schema(example = "otpauth://totp/Telepy%3Aadmin%40telepy.example.com?secret=…")]
    pub otpauth_uri: String,
    /// The otpauth URI as an SVG QR code
    pub qr_svg: String,
}

#[derive(ToSchema)]
pub struct TotpEnableRequest {
    #[schema(example = "123456")]
    pub code: String,
}

#[derive(ToSchema)]
pub struct RecoveryCodes {
    /// Shown once; each works one time
    #[schema(example = json!(["abcd-efgh-jkmn"]))]
    pub recovery_codes: Option<Vec<String>>,
}
