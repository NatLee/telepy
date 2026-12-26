//! 個人 SSH 公鑰（`api::user_keys`）與建立通道金鑰（`api::reverse_keys`）。
//! Personal SSH public keys (`api::user_keys`) and tunnel key creation (`api::reverse_keys`).

use super::*;

#[derive(ToSchema)]
pub struct UserKey {
    pub id: i64,
    pub host_friendly_name: String,
    pub key: String,
    pub description: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub user: i64,
    /// `SHA256:…` (same as `ssh-keygen -lf`); null when the stored key cannot be parsed
    pub fingerprint: Option<String>,
    /// ED25519 / RSA / ECDSA / SK-ED25519 / SK-ECDSA
    pub key_type: Option<String>,
    pub bits: Option<u32>,
    pub comment: Option<String>,
    /// Last successful SSH gateway login with this key
    pub last_used_at: Option<String>,
    pub last_used_ip: Option<String>,
    /// 到期時間；null = 不到期。到期後 gateway 拒絕它、裝置清單把它移除。/ Expiry; null = never. Expired keys are refused and removed from devices.
    pub expires_at: Option<String>,
    pub expired: bool,
    /// 它在哪些金鑰群組（`/api/reverse/user/key-groups`；由小到大；空 = 未分組）。一把金鑰可以在好幾組。
    /// The key groups it is in (ascending; empty = none). A key may be in several.
    pub group_ids: Vec<i64>,
    /// 舊欄位：`group_ids` 的第一個（沒有 = null）。/ Older field: the first of `group_ids` (null without).
    pub group_id: Option<i64>,
    /// 這把也是你哪些隧道的裝置金鑰（那台電腦既是裝置、也拿這把連別的裝置）；通常是空的。
    /// Your tunnels whose device key this also is (that computer is a device and reaches others with it); usually empty.
    pub device_of: Vec<NamedRef>,
}

/// 這個站台對個人金鑰效期的規則（新增 / 續期的表單用）。/ The site's rules for a personal key's lifetime (for the add / renew form).
#[derive(ToSchema)]
pub struct UserKeyLimits {
    /// 金鑰最長可以用幾天；0 = 不限，可以不到期。/ The longest a key may live, in days; 0 = no limit, and a key may never expire.
    pub max_days: i64,
    /// 到期前幾天開始提醒。/ How many days ahead the expiry notice goes out.
    pub soon_days: i64,
}

#[derive(ToSchema)]
pub struct UserKeyWrite {
    pub host_friendly_name: String,
    pub key: String,
    pub description: Option<String>,
    /// RFC 3339 時間或 `YYYY-MM-DD`（那天 UTC 結束）；null = 不到期。沒給時用站台的 `user_key_max_days`（0 = 不到期）。
    /// RFC 3339 or `YYYY-MM-DD` (end of that day, UTC); null = never. Omitted = the site's `user_key_max_days` (0 = never).
    #[schema(example = "2026-12-31")]
    pub expires_at: Option<String>,
    /// 放進這些金鑰群組（它們授予的裝置都會裝上）。/ Put it in these key groups (every device they are granted to gets it).
    pub group_ids: Option<Vec<i64>>,
    /// 舊欄位：放進一個金鑰群組（給了 `group_ids` 就不看）。/ Older field: put it in one key group (ignored when `group_ids` is given).
    pub group_id: Option<i64>,
}

#[derive(ToSchema)]
pub struct UserKeyPatch {
    pub description: Option<String>,
    /// 續期或改到期時間（null = 不到期，站台有上限時不允許）。/ Renew or change the expiry (null = never, refused under a site limit).
    pub expires_at: Option<String>,
    /// 它要在哪些金鑰群組（整組取代；[] = 都不在）；沒給 = 不動。/ The key groups it should be in (replaces the set; [] =
    /// none); absent = unchanged.
    pub group_ids: Option<Vec<i64>>,
    /// 舊欄位：一個群組（null = 都不在）；金鑰在好幾組時拒絕（請用 `group_ids`）。/ Older field: one group (null = none);
    /// refused while the key is in several groups (use `group_ids`).
    pub group_id: Option<i64>,
}

#[derive(ToSchema)]
pub struct IssuedToken {
    pub token: String,
    pub issuer: UserRef,
    pub created_at: String,
}

#[derive(ToSchema)]
pub struct CreateKeyRequest {
    pub host_friendly_name: String,
    pub key: String,
    pub description: Option<String>,
    /// `mine` starts the device key list with all of your keys; `empty` (default) starts it empty
    pub key_list: Option<String>,
}

#[derive(ToSchema)]
pub struct CreatedKey {
    pub id: i64,
    pub host_friendly_name: String,
    pub key: String,
    /// This tunnel's own service key (`type base64 comment`): the device authorizes it so Telepy can log in
    pub service_key: String,
    /// The SSH port devices connect to (REVERSE_SERVER_SSH_PORT), as a string
    pub port: String,
    pub issuer: UserRef,
    pub reverse_port: i64,
    pub description: Option<String>,
}

#[derive(ToSchema)]
pub struct DuplicateCheckRequest {
    pub host_friendly_name: String,
    pub key: String,
}

#[derive(ToSchema)]
pub struct DuplicateCheck {
    /// Another tunnel already has this name, ignoring case (ssh lowercases host names)
    pub host_friendly_name_exists: bool,
    /// Why the name can't be a tunnel name: name_empty | name_too_long | name_first_char | name_chars | name_digits | name_address | name_last_char | name_localhost, or name_refused when the site's list of names no tunnel is given has it (null = fine)
    pub host_friendly_name_problem: Option<String>,
    /// The key cannot be used: it is any user's device key already (comment ignored), another user's personal key, or Telepy's service key
    pub key_exists: bool,
    /// Why: taken | personal | service (null when the key is free)
    pub key_reason: Option<String>,
    /// The key is free and is one of your own personal keys: the device will be the computer you work from (both roles); null otherwise
    pub key_personal: Option<NamedRef>,
    pub message: Option<String>,
    pub error: Option<String>,
}
