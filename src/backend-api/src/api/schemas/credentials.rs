//! 憑證保管庫：儲存的帳密。
//! Credential vault: saved credentials.

use super::*;

// ---------------------------------------------------------------- Credential vault

#[derive(ToSchema)]
pub struct SavedCredential {
    pub id: i64,
    pub label: String,
    /// rdp | vnc
    pub protocol: String,
    pub tunnel_id: i64,
    pub tunnel_name: Option<String>,
    /// null = the device itself
    pub lan_host_id: Option<i64>,
    pub lan_host: Option<String>,
    pub port: Option<i64>,
    pub login: String,
    pub domain: String,
    /// The password itself is never returned
    pub has_password: bool,
    /// `ssh` rows only: a private key is stored (never returned)
    pub has_key: bool,
    pub created_at: String,
    pub last_used_at: Option<String>,
}

#[derive(ToSchema)]
pub struct SavedCredentialCreate {
    pub label: String,
    /// `rdp`, `vnc`, `rustdesk`, or `ssh` (a LAN host's SSH login for the web terminal's hop)
    pub protocol: String,
    pub tunnel_id: i64,
    pub lan_host_id: Option<i64>,
    pub port: Option<u16>,
    pub login: Option<String>,
    pub domain: Option<String>,
    /// Required for rdp / vnc / rustdesk; for `ssh` a password and / or `private_key`
    pub password: Option<String>,
    /// `ssh` only: an unencrypted private key (OpenSSH or PEM); keys with a passphrase are refused
    pub private_key: Option<String>,
}

#[derive(ToSchema)]
pub struct SavedCredentialUpdate {
    pub label: Option<String>,
    pub port: Option<u16>,
    pub login: Option<String>,
    pub domain: Option<String>,
    /// Leave out to keep the current password (`ssh`: an empty string removes it)
    pub password: Option<String>,
    /// `ssh` only: replace the private key (an empty string removes it)
    pub private_key: Option<String>,
}
