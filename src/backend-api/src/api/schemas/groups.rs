//! 通道群組與金鑰群組。
//! Tunnel groups and key groups.

use super::*;

// ---------------------------------------------------------------- groups

/// 我的通道群組（照我排的順序）；改動回傳整份。/ My tunnel groups, in my order; every write answers the whole list.
#[derive(ToSchema)]
pub struct TunnelGroups {
    pub groups: Vec<TunnelGroup>,
    /// The group just created or changed (null for list / delete / reorder)
    pub group: Option<TunnelGroup>,
}

#[derive(ToSchema)]
pub struct TunnelGroup {
    pub id: i64,
    #[schema(example = "Production")]
    pub name: String,
    /// Free text, up to 500 characters ("" = none)
    #[schema(example = "Customer-facing web servers")]
    pub description: String,
    /// Same rules as tunnel labels: lowercase, sorted, up to 12
    #[schema(example = json!(["env=prod", "web"]))]
    pub labels: Vec<String>,
    pub position: i64,
    /// Tunnels in it that I can see
    pub tunnel_ids: Vec<i64>,
    pub created_at: String,
}

#[derive(ToSchema)]
pub struct TunnelGroupWrite {
    /// 1–48 characters, unique among your groups (ignoring case)
    #[schema(example = "Production")]
    pub name: String,
    pub description: Option<String>,
    pub labels: Option<Vec<String>>,
    /// Tunnels to move into it (out of any other group)
    pub tunnel_ids: Option<Vec<i64>>,
}

/// Only the fields given change; `description` / `labels` null clears them. Everything is checked before anything is written.
#[derive(ToSchema)]
pub struct TunnelGroupUpdate {
    pub name: Option<String>,
    /// Up to 500 characters
    pub description: Option<String>,
    /// Same rules as tunnel labels (up to 12)
    pub labels: Option<Vec<String>>,
    /// The group's tunnels (replaces the set: listed tunnels move in from other groups, the rest become ungrouped); absent or null = unchanged
    pub tunnel_ids: Option<Vec<i64>>,
}

/// Only the fields given change; `description` / `labels` null clears them. Everything is checked before anything is written.
#[derive(ToSchema)]
pub struct KeyGroupUpdate {
    pub name: Option<String>,
    /// Up to 500 characters
    pub description: Option<String>,
    /// Same rules as tunnel labels (up to 12)
    pub labels: Option<Vec<String>>,
    /// The group's keys (replaces the set; their other groups are untouched); absent or null = unchanged
    pub key_ids: Option<Vec<i64>>,
}

/// Group ids in the new order; groups not listed keep their order after them.
#[derive(ToSchema)]
pub struct GroupOrder {
    pub ids: Vec<i64>,
}

/// The whole member list: listed tunnels move in, former members not listed become ungrouped.
#[derive(ToSchema)]
pub struct TunnelGroupMembers {
    pub tunnel_ids: Vec<i64>,
}

#[derive(ToSchema)]
pub struct TunnelGroupChoice {
    /// One of your tunnel groups, or null to take the tunnel out of its group
    pub group_id: Option<i64>,
}

/// 我的金鑰群組（依名稱）；改動回傳整份。/ My key groups by name; every write answers the whole list.
#[derive(ToSchema)]
pub struct KeyGroups {
    pub groups: Vec<KeyGroup>,
    pub group: Option<KeyGroup>,
}

#[derive(ToSchema)]
pub struct KeyGroup {
    pub id: i64,
    #[schema(example = "Laptops")]
    pub name: String,
    pub description: String,
    pub labels: Vec<String>,
    pub key_ids: Vec<i64>,
    pub grants: Vec<KeyGroupGrant>,
    pub created_at: String,
}

/// A key group given to one tunnel or one of your tunnel groups (exactly one is set). Live: keys added to the
/// group and tunnels added to the tunnel group are installed on the next sync, removed ones are taken off.
#[derive(ToSchema)]
pub struct KeyGroupGrant {
    pub id: i64,
    pub tunnel: Option<NamedRef>,
    pub tunnel_group: Option<NamedRef>,
    /// Account names the keys go into (null = every account you may use there)
    pub accounts: Option<Vec<String>>,
    pub created_at: String,
}

#[derive(ToSchema)]
pub struct KeyGroupWrite {
    #[schema(example = "Laptops")]
    pub name: String,
    pub description: Option<String>,
    pub labels: Option<Vec<String>>,
    /// Your keys to put in it (they stay in their other groups too)
    pub key_ids: Option<Vec<i64>>,
}

#[derive(ToSchema)]
pub struct KeyGroupMembers {
    /// 這組的金鑰（整組取代；不影響它們在別的群組）。/ The group's keys (replaces the set; their other groups are untouched).
    pub key_ids: Vec<i64>,
}

#[derive(ToSchema)]
pub struct KeyGroupGrantTarget {
    /// A tunnel you can see (or give `tunnel_group_id`)
    pub tunnel_id: Option<i64>,
    /// One of your tunnel groups (or give `tunnel_id`)
    pub tunnel_group_id: Option<i64>,
}

#[derive(ToSchema)]
pub struct KeyGroupGrantWrite {
    /// Several places at once (all checked before any is written; one already granted gets these accounts). Give
    /// either this or one `tunnel_id` / `tunnel_group_id`.
    #[schema(example = json!([{"tunnel_id": 12}, {"tunnel_group_id": 3}]))]
    pub targets: Option<Vec<KeyGroupGrantTarget>>,
    /// A tunnel you can see (or give `tunnel_group_id`, or `targets`)
    pub tunnel_id: Option<i64>,
    /// One of your tunnel groups (or give `tunnel_id`, or `targets`)
    pub tunnel_group_id: Option<i64>,
    /// Account names to limit it to; null / absent = every account you may use
    #[schema(example = json!(["deploy"]))]
    pub accounts: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub struct KeyGroupGrantAccounts {
    pub accounts: Option<Vec<String>>,
}
