//! 裝置上的金鑰：清單、矩陣、SSH 檢查、authorized_keys 稽核，以及裝置主機金鑰釘選（`api::host_keys`）。
//! Keys on a device: lists, the matrix, SSH checks, the authorized_keys audit, and host-key pinning (`api::host_keys`).

use super::*;

// ---------------------------------------------------------------- Device host key pinning

#[derive(ToSchema)]
pub struct DeviceHostKey {
    #[schema(example = "ssh-ed25519")]
    pub key_type: String,
    #[schema(example = "SHA256:…")]
    pub fingerprint: String,
    /// `type base64`
    pub public_key: String,
    /// first_use | join (sent by the install script) | accepted
    pub source: String,
    /// Connections that presented this key (rejected keys)
    pub attempts: i64,
    pub first_seen: String,
    pub last_seen: String,
}

#[derive(ToSchema)]
pub struct DeviceHostKeys {
    /// Keys Telepy trusts for this device (pinned on first use, sent by the install script and proven by the first connection, or confirmed by the owner)
    pub pinned: Vec<DeviceHostKey>,
    /// Different keys the device presented since; connections were refused
    pub rejected: Vec<DeviceHostKey>,
    /// Keys the join script sent that no connection has proven yet: not pinned, and no claim on the machine
    pub unverified: Vec<DeviceHostKey>,
    /// Owner or ADMIN sharee: may accept or forget
    pub can_manage: bool,
    /// Other tunnels of yours that trust the same host key, i.e. the same machine (only those you can see)
    pub same_machine: Vec<SameMachineTunnel>,
    /// The last connection refused because the machine's host key is pinned by another account's tunnel (null = none)
    pub refused_claim: Option<RefusedClaim>,
}

#[derive(ToSchema)]
pub struct RefusedClaim {
    pub key_type: String,
    pub fingerprint: String,
    pub at: String,
}

#[derive(ToSchema)]
pub struct HostKeyAccept {
    /// Fingerprint of the refused key to trust
    pub fingerprint: String,
}

// ---------------------------------------------------------------- device keys

#[derive(ToSchema)]
pub struct DeviceKeyTarget {
    /// OS account on the device
    pub username: String,
    /// installed / pending / error
    pub status: String,
    pub error: Option<String>,
}

#[derive(ToSchema)]
pub struct DeviceKeyOwner {
    pub id: i64,
    pub username: String,
}

#[derive(ToSchema)]
pub struct DeviceKeyEntry {
    pub user_key_id: i64,
    pub name: String,
    pub fingerprint: Option<String>,
    pub key_type: Option<String>,
    pub owner: DeviceKeyOwner,
    pub mine: bool,
    /// The owner's account is disabled: the entry stays on the list, but Telepy takes the key off the device (back on re-enable)
    pub owner_disabled: bool,
    pub added_by: String,
    pub created_at: String,
    /// Login account ids this key is limited to on the direct entry (null = every account its owner may use)
    pub accounts: Option<Vec<i64>>,
    /// The key is on the list directly (it can also come through key groups, see `groups`)
    pub direct: bool,
    /// Key group grants that bring the key here
    pub groups: Vec<KeyGroupSource>,
    /// One per OS account the key goes into (the owner's allowed accounts ∩ the chosen accounts of every source)
    pub targets: Vec<DeviceKeyTarget>,
}

/// A key group grant that puts a key on a device.
#[derive(ToSchema)]
pub struct KeyGroupSource {
    /// Key group id
    pub id: i64,
    pub name: String,
    /// When granted through a tunnel group: which one
    pub tunnel_group: Option<NamedRef>,
    /// Account names the grant is limited to (null = all)
    pub accounts: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub struct DeviceKeyRemoval {
    pub username: String,
    pub fingerprint: String,
    pub owner: Option<String>,
    /// pending / error
    pub status: String,
    pub error: Option<String>,
}

#[derive(ToSchema)]
pub struct DeviceKeySync {
    pub username: String,
    pub ok: bool,
    pub error: Option<String>,
    pub synced_at: String,
}

#[derive(ToSchema)]
pub struct DeviceKeyTunnel {
    pub id: i64,
    pub host_friendly_name: String,
    pub online: bool,
    /// owner / admin / edit / view
    pub role: String,
}

#[derive(ToSchema)]
pub struct MyKeyChoice {
    pub id: i64,
    pub name: String,
    pub fingerprint: Option<String>,
    pub key_type: Option<String>,
    pub in_list: bool,
    /// When on the list: login account ids it is limited to (null = all)
    pub accounts: Option<Vec<i64>>,
    /// Its key groups (ascending; empty = none)
    pub group_ids: Vec<i64>,
    /// Older field: the first of `group_ids` (null = none)
    pub group_id: Option<i64>,
    /// Key group grants that put it on this device
    pub via_groups: Vec<KeyGroupSource>,
}

/// One of your key groups, as seen from a device.
#[derive(ToSchema)]
pub struct MyKeyGroupHere {
    pub id: i64,
    pub name: String,
    pub key_count: i64,
    /// The group is granted to this device directly
    pub grant: Option<KeyGroupGrantHere>,
    /// The group is granted to your tunnel group that holds this device
    pub via_tunnel_group: Option<KeyGroupGrantVia>,
}

#[derive(ToSchema)]
pub struct KeyGroupGrantHere {
    pub id: i64,
    pub accounts: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub struct KeyGroupGrantVia {
    /// Tunnel group id
    pub id: i64,
    pub name: String,
    pub grant_id: i64,
    pub accounts: Option<Vec<String>>,
}

/// A login account with its id (for the per-key account choice).
#[derive(ToSchema)]
pub struct DeviceAccount {
    pub id: i64,
    pub username: String,
}

/// What Telepy knows about the device's OS (null until the device was dialed).
#[derive(ToSchema)]
pub struct DevicePlatform {
    /// Windows: administrators' keys go to `%ProgramData%\ssh\administrators_authorized_keys`
    pub windows: bool,
    /// Why the probe failed (the device is then treated as not Windows)
    pub error: Option<String>,
    /// The probe failed on a device with signs of Windows (it was Windows before, or keys sit in the shared administrators file): key changes wait until the probe works
    pub held: bool,
}

/// A device's key list. Owners and ADMIN sharees see every entry and pending removals; other sharees see their own.
#[derive(ToSchema)]
pub struct DeviceKeys {
    pub tunnel: DeviceKeyTunnel,
    /// Per-account merged view: the list × what Telepy installed × the file as last read
    pub view: DeviceKeyView,
    pub platform: Option<DevicePlatform>,
    /// Owner or ADMIN sharee
    pub can_manage: bool,
    /// OS accounts the caller may use here (their keys go into these, or a chosen subset)
    pub accounts: Vec<String>,
    /// The same accounts with their ids (what `accounts` on an entry refers to)
    pub account_ids: Vec<DeviceAccount>,
    pub entries: Vec<DeviceKeyEntry>,
    /// Keys Telepy installed that must go (access revoked, key deleted …), removed once the device is online
    pub removals: Vec<DeviceKeyRemoval>,
    pub sync: Vec<DeviceKeySync>,
    pub my_keys: Vec<MyKeyChoice>,
    /// Your key groups and whether each reaches this device
    pub my_key_groups: Vec<MyKeyGroupHere>,
    /// 管理者才有：每個人怎麼拿到這條通道（看別人的金鑰時說明來源）。/ Managers only: how each person has this tunnel (explains others' keys).
    pub people: Vec<DevicePerson>,
}

#[derive(ToSchema)]
pub struct DevicePerson {
    pub id: i64,
    pub username: String,
    /// owner = 通道擁有者；share = 分享對象。/ owner = the tunnel's owner; share = someone it is shared with.
    #[schema(example = "share")]
    pub access: String,
    /// 現在有效的權限（只有 share）。/ The permission in force (share only).
    pub permission: Option<String>,
    /// 經由哪個群組分享（null = 直接分享）。/ The group it is shared through (null = directly).
    pub via_group: Option<String>,
    /// 分享到什麼時候（UTC）。/ When the share ends (UTC).
    pub expires_at: Option<String>,
    pub is_active: bool,
    /// 有直接分享（不是經由群組）。/ Holds a direct share (not through a group).
    pub direct: Option<bool>,
    /// 經由的每一個群組分享（權限、到期各自的）。/ Every group share they hold it through (each with its own permission and end).
    pub groups: Option<Vec<DevicePersonGroup>>,
}

#[derive(ToSchema)]
pub struct DevicePersonGroup {
    pub group: String,
    pub permission: String,
    pub expires_at: Option<String>,
}

#[derive(ToSchema)]
pub struct DeviceKeyView {
    pub accounts: Vec<DeviceKeyViewAccount>,
}

#[derive(ToSchema)]
pub struct DeviceKeyViewAccount {
    pub username: String,
    /// `~/.ssh/authorized_keys`, or `%ProgramData%\ssh\administrators_authorized_keys` for a Windows administrator
    pub file: String,
    /// A member of the local Administrators group on a Windows device (sshd ignores its own authorized_keys)
    pub windows_admin: bool,
    /// When Telepy last read this account's authorized_keys (null = never; "sync" re-reads)
    pub checked_at: Option<String>,
    /// Whether the file exists (null until read)
    pub exists: Option<bool>,
    /// Last sync or read error of this account
    pub error: Option<String>,
    pub rows: Vec<DeviceKeyViewRow>,
}

/// One key in one account. Owners / ADMIN sharees see every row; other users only their own keys.
#[derive(ToSchema)]
pub struct DeviceKeyViewRow {
    /// service / installed / pending / error / removing / manual (a Telepy user's key added by hand) / unknown / invalid
    pub state: String,
    /// Seen in the file at `checked_at`
    pub verified: bool,
    /// On the device's key list
    pub on_list: bool,
    /// The viewer's own key
    pub mine: bool,
    pub user_key_id: Option<i64>,
    pub name: Option<String>,
    pub owner: Option<String>,
    pub fingerprint: Option<String>,
    pub key_type: Option<String>,
    pub bits: Option<u32>,
    pub comment: Option<String>,
    pub options: Option<String>,
    /// First line holding this key
    pub line_no: Option<i64>,
    /// Lines holding this key (more than 1 when it was pasted twice; removing it removes every one)
    pub line_count: i64,
    pub error: Option<String>,
    /// First 120 characters of an unreadable line
    pub raw: Option<String>,
    /// For keys on the list: the login account ids the key is limited to (null = all; the union of every source)
    pub accounts: Option<Vec<i64>>,
    /// For keys on the list: listed directly (can be taken off the list directly)
    pub direct: bool,
    /// For keys on the list: the key groups that bring it here
    pub groups: Vec<NamedRef>,
    /// The key owner's account is disabled (`removing`: Telepy is taking it off; `manual`: added by hand, Telepy leaves it)
    pub owner_disabled: bool,
    /// The tunnels whose device key this is (that device connects to Telepy with it); `id` / `name` null = a tunnel you cannot see
    pub device_of: Vec<ViewRowDeviceOf>,
}

#[derive(ToSchema)]
pub struct ViewRowDeviceOf {
    pub id: Option<i64>,
    pub name: Option<String>,
}

/// `POST …/ssh-check`: the keys this computer's ssh would offer.
#[derive(ToSchema)]
pub struct SshCheckRequest {
    /// The device login account to check (absent = the one the terminal would pick: the default, else the only one)
    pub account: Option<String>,
    /// OpenSSH SHA256 fingerprints (`SHA256:…`) of the public keys ssh would offer, in the order it offers them (≤ 32)
    pub fingerprints: Vec<String>,
    /// Whether Telepy signs in to the device to look at the account's authorized_keys now. Absent = only before answering
    /// not_on_device; true = before any answer (how the device is now); false = not at all (for asking again and again
    /// while waiting). It can't look while the device is offline or wants a confirmation in the web first, and doesn't when
    /// the state is unknown anyway. Without a look not_on_device is never the answer. After a look that failed, its answer
    /// serves for 10 seconds
    pub read_now: Option<bool>,
}

/// One of your keys in an ssh check.
#[derive(ToSchema)]
pub struct SshCheckKey {
    pub id: i64,
    pub name: String,
    pub fingerprint: String,
    pub key_type: String,
    pub expired: bool,
    pub expires_at: Option<String>,
}

/// The device hop of an ssh check.
#[derive(ToSchema)]
pub struct SshCheckDevice {
    /// installed (Telepy put it there) / added_by_hand (in the account's file, put there another way) / unverified
    /// (installed by Telepy's records, which looking at the file for this answer couldn't confirm) / pending (on the list,
    /// not in the file: not installed yet, or taken out since and about to be put back) / error (on the list, installing it
    /// failed and is tried again later) / not_on_device (not on the list, and not in the file Telepy looked at for this
    /// answer) / not_listed (not on the list, and the file wasn't seen for this answer or may not be the one the device
    /// reads, so the key may have been added another way) / unknown (no key passes the gateway, or no account was checked:
    /// none was given and none stands out, or it is one you may not use)
    pub state: String,
    /// The offered key most likely to get in (the one the state is about). Null for added_by_hand when it is one Telepy
    /// doesn't know as yours, or an expired one: ssh offers it to the device all the same
    pub key: Option<SshCheckKey>,
    /// The sync error for `error`; for `unverified` and `not_listed`, why looking at the file didn't settle it (not
    /// readable, not known which key file the device reads, or Telepy itself busy with the file at that moment)
    pub error: Option<String>,
    /// The login account ids the key's direct list entry is limited to (null = not listed directly, or every account)
    pub listed_accounts: Option<Vec<i64>>,
    /// When Telepy read that account's authorized_keys, if the answer goes by it
    pub file_read_at: Option<String>,
    /// For not_listed / not_on_device: the `accounts` to send to `POST …/device-keys` with this key so it reaches this
    /// account without widening it to every account (null = nothing to place)
    pub place_accounts: Option<Vec<i64>>,
}

/// `POST …/ssh-check`: whether this computer's ssh gets into the device, hop by hop.
#[derive(ToSchema)]
pub struct SshCheck {
    /// Nothing Telepy knows of stands in the way
    pub ready: bool,
    /// In path order: keys_off / no_key / key_expired / no_access / account_not_allowed / step_up / offline /
    /// not_on_device / not_listed / unverified / pending / sync_error
    pub problems: Vec<String>,
    #[schema(value_type = Object, example = json!({"id": 4, "name": "box", "online": true, "require_step_up": false}))]
    pub tunnel: serde_json::Value,
    #[schema(value_type = Object, example = json!({"username": "pi", "id": 9, "allowed": true}))]
    pub account: serde_json::Value,
    /// The gateway hop: ok / no_key / expired / keys_off
    pub gateway: String,
    /// The offered keys that are yours
    pub matched: Vec<SshCheckKey>,
    /// How many unexpired personal keys you have registered at all
    pub registered: i64,
    pub device: SshCheckDevice,
    #[schema(value_type = Object, example = json!({"required": true, "confirmed": false, "window_secs": 900}))]
    pub step_up: serde_json::Value,
    /// You may reach the device's sshd (owner, ADMIN, or at least one allowed account)
    pub reach: bool,
}

#[derive(ToSchema)]
pub struct DeviceKeysAdd {
    /// Ids of your own keys to add to the device's list
    pub user_key_ids: Vec<i64>,
    /// Limit the keys to these login account ids (null / absent = every account you may use)
    pub accounts: Option<Vec<i64>>,
}

/// `PATCH …/device-keys/{key_id}`: which login accounts the key goes into.
#[derive(ToSchema)]
pub struct DeviceKeyAccounts {
    /// Login account ids (non-empty), or null for every account the owner may use
    pub accounts: Option<Vec<i64>>,
}

#[derive(ToSchema)]
pub struct AuthorizedKeyLine {
    pub line_no: i64,
    /// service / managed / telepy_user / unknown / invalid
    pub kind: String,
    pub key_type: Option<String>,
    pub bits: Option<u32>,
    pub fingerprint: Option<String>,
    pub comment: Option<String>,
    pub options: Option<String>,
    /// In the device key list for this account
    pub in_list: Option<bool>,
    /// Telepy user who owns this key (managed / telepy_user)
    pub owner: Option<String>,
    pub key_name: Option<String>,
    /// First 120 characters of an unparseable line
    pub raw: Option<String>,
}

#[derive(ToSchema)]
pub struct AuthorizedKeysAccount {
    pub username: String,
    pub ok: bool,
    pub error: Option<String>,
    pub exists: bool,
    pub lines: Vec<AuthorizedKeyLine>,
}

#[derive(ToSchema)]
pub struct AuthorizedKeysAudit {
    pub tunnel_id: i64,
    pub accounts: Vec<AuthorizedKeysAccount>,
}

/// Send `fingerprint` for one key (errors if it can't be removed) or `fingerprints` for a batch
/// (one rewrite of the file; keys that can't be removed are reported in `skipped`).
#[derive(ToSchema)]
pub struct AuthorizedKeyRemove {
    pub username: String,
    pub fingerprint: Option<String>,
    /// 1 to 10000 fingerprints
    pub fingerprints: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub struct AuthorizedKeyRemoved {
    /// Lines removed
    pub removed: i64,
    /// Keys removed
    pub keys: i64,
    pub skipped: Vec<AuthorizedKeySkipped>,
    /// Undo handle for `POST …/authorized-keys/restore/{removal_id}` (null when nothing was removed); kept 7 days
    pub removal_id: Option<i64>,
}

/// One manual removal from an account's authorized_keys (restorable for 7 days).
#[derive(ToSchema)]
pub struct AuthorizedKeyRemoval {
    pub id: i64,
    pub username: String,
    /// Keys removed
    pub keys: i64,
    /// Lines removed
    pub lines: i64,
    pub removed_by: String,
    pub removed_at: String,
    /// Set once restored
    pub restored_at: Option<String>,
}

#[derive(ToSchema)]
pub struct AuthorizedKeyRemovals {
    pub tunnel_id: i64,
    pub retention_days: i64,
    /// Newest first
    pub removals: Vec<AuthorizedKeyRemoval>,
}

#[derive(ToSchema)]
pub struct AuthorizedKeyRestored {
    /// Lines appended back
    pub restored: i64,
    /// Lines skipped because that key is in the file again
    pub skipped: i64,
    pub username: String,
}

/// A key the batch left alone.
#[derive(ToSchema)]
pub struct AuthorizedKeySkipped {
    pub fingerprint: String,
    /// `not_found` | `service_key` | `in_key_list`
    pub code: String,
}

#[derive(ToSchema)]
pub struct KeyDeviceKey {
    pub user_key_id: i64,
    /// Login account ids the direct entry is limited to (null = all)
    pub accounts: Option<Vec<i64>>,
    /// On the device's list directly
    pub direct: bool,
    /// Key group grants that bring it here
    pub groups: Vec<KeyGroupSource>,
    pub targets: Vec<DeviceKeyTarget>,
}

/// One device you can use, with the state of your keys on it (keys-page matrix; sorted by device name).
#[derive(ToSchema)]
pub struct KeyDevice {
    pub tunnel_id: i64,
    pub host_friendly_name: String,
    pub online: bool,
    pub role: String,
    /// My tunnel group for it (null = ungrouped)
    pub group_id: Option<i64>,
    pub accounts: Vec<String>,
    /// The same accounts with ids
    pub account_list: Vec<DeviceAccount>,
    /// Your keys that are in this device's list
    pub keys: Vec<KeyDeviceKey>,
}
