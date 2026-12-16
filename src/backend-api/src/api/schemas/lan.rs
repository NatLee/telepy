//! 區網主機與探索、掃描排程、拓樸，以及區網主機的檔案（`api::lan_files`）。
//! LAN hosts and discovery, scan schedules, the topology, and LAN host files (`api::lan_files`).

use super::*;

// ---------------------------------------------------------------- LAN hosts / discovery (#20)

/// Another device that also reaches the same LAN machine (same public IP, same MAC or address).
#[derive(ToSchema)]
pub struct LanHostVia {
    pub tunnel_id: i64,
    #[schema(example = "garage-nas")]
    pub tunnel_name: String,
    /// That device's own row for the machine
    pub host_id: i64,
    #[schema(example = "192.168.1.20")]
    pub address: String,
}

/// A device behind the same public IP.
#[derive(ToSchema)]
pub struct LanPeerDevice {
    /// Tunnel id
    pub id: i64,
    pub name: String,
}

#[derive(ToSchema)]
pub struct LanHost {
    pub id: i64,
    pub tunnel_id: i64,
    #[schema(example = "192.168.1.20")]
    pub address: String,
    #[schema(example = "nas.lan")]
    pub hostname: Option<String>,
    pub mac: Option<String>,
    /// Other devices of yours behind the same public IP that list the same machine (at most 4): other ways in
    pub also_via: Vec<LanHostVia>,
    /// Ports open at the last scan
    pub open_ports: Vec<i64>,
    /// Web ports with their URLs: the scheme a scan saw, else the port's usual one
    pub web: Vec<LanWebLink>,
    /// What the last scan recognised per port: `{port, proto, status?, title?, server?, location?, realm?, banner?, cert? {subject, issuer, org, not_after, self_signed, names}}`
    pub services: Vec<serde_json::Value>,
    /// What the machine is, from those clues: `{product, kind (router, network, nas, hypervisor, server, computer, printer, camera, media, iot, phone), os?, by {source, text}}`; null when unknown
    pub identity: Option<serde_json::Value>,
    #[schema(example = "SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13")]
    pub ssh_banner: Option<String>,
    pub label: Option<String>,
    /// Default login user on this machine
    pub username: Option<String>,
    pub ssh_port: i64,
    /// `scan` or `manual`
    /// `scan` | `manual` | `self` (what the device itself listens on, address `localhost`)
    pub source: String,
    pub first_seen: Option<String>,
    pub last_seen: Option<String>,
    /// When a scan (of its network, or a check of this host) last covered it
    pub checked_at: Option<String>,
    /// The device's own listening services (`source = self`)
    pub own: bool,
    /// The device's default gateway
    pub gateway: bool,
    /// A scan covered it after it was last seen
    pub missing: bool,
    /// What the last scan of its network changed for it: `{new, opened, closed}`; null = nothing
    #[schema(value_type = Option<Object>)]
    pub since_last: Option<serde_json::Value>,
    /// You watch it: scans that find it gone, back or with other ports tell you
    pub watched: bool,
    /// The person's notes (scans never touch them)
    pub notes: Option<String>,
    /// Labels, the tunnel label rules (at most 12)
    pub labels: Vec<String>,
    /// The last "which OS" check (only after someone asked for this host): `{family (windows / linux / macos / bsd / network / unix), name, confidence (high / medium / low / none), evidence [{source (ttl / http / vendor / ssh / smb / nmap), text, family, name, weight}], conflict, nmap (ran / absent / unprivileged / windows), at, by}`
    #[schema(value_type = Option<Object>)]
    pub os_check: Option<serde_json::Value>,
    pub created_at: String,
}

#[derive(ToSchema)]
pub struct LanSchedule {
    /// One of 3600, 21600, 43200, 86400, 604800
    #[schema(example = 21600)]
    pub every_secs: i64,
    /// The device account the scans use
    pub username: Option<String>,
    /// null = the device's own networks
    pub subnets: Option<Vec<String>>,
    /// null = the default ports
    pub ports: Option<Vec<i64>>,
    pub identify: bool,
    pub next_at: String,
    pub last_at: Option<String>,
    pub last_error: Option<String>,
    /// Who set it (scans run as them, with their permission checked every time)
    pub by: Option<String>,
    pub updated_at: String,
}

#[derive(ToSchema)]
pub struct LanScheduleInput {
    /// One of 3600, 21600, 43200, 86400, 604800
    #[schema(example = 21600)]
    pub every_secs: i64,
    pub username: Option<String>,
    pub subnets: Option<Vec<String>>,
    pub ports: Option<Vec<i64>>,
    /// Default true
    pub identify: Option<bool>,
}

#[derive(ToSchema)]
pub struct LanWebLink {
    pub port: i64,
    /// `http` or `https`
    pub scheme: String,
    #[schema(example = "https://192.168.1.20:5001/")]
    pub url: String,
}

#[derive(ToSchema)]
pub struct LanScanStatus {
    pub scan_id: String,
    pub tunnel_id: i64,
    pub started_by: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    /// connecting | networks | discovery | ports | identify | names | self | done | failed
    pub phase: String,
    #[schema(example = json!(["192.168.1.0/24"]))]
    pub networks: Vec<String>,
    pub ports: Vec<i64>,
    pub probed: i64,
    pub total: i64,
    pub hosts_found: i64,
    pub error: Option<String>,
    /// What changed since the previous scan, once done: `{new, gone, changed [{address, opened, closed}]}`
    #[schema(value_type = Option<Object>)]
    pub changes: Option<serde_json::Value>,
    pub gateway: Option<String>,
    /// `manual` | `schedule` | `check`
    pub trigger: String,
    /// The host a `check` looks at
    pub host_id: Option<i64>,
}

#[derive(ToSchema)]
pub struct LanHostList {
    pub hosts: Vec<LanHost>,
    /// Other devices of yours with the same public IP (at most 8)
    pub same_public_ip: Vec<LanPeerDevice>,
    pub scan: Option<LanScanStatus>,
    /// The last scan of the networks: `{networks, gateway, scanned_at, changes}`
    #[schema(value_type = Option<Object>)]
    pub lan: Option<serde_json::Value>,
    pub schedule: Option<LanSchedule>,
    /// The site switch is on and the user owns the tunnel or has ADMIN
    pub can_scan: bool,
    /// The user may add / edit / remove hosts (EDIT)
    pub can_edit: bool,
}

#[derive(ToSchema)]
pub struct LanHostWrite {
    /// IPv4 address on a private network, or a hostname
    pub address: String,
    pub label: Option<String>,
    /// Default login on this machine (letters, digits, `.`, `_`, `-`; up to 64)
    pub username: Option<String>,
    #[schema(example = 22)]
    pub ssh_port: Option<i64>,
}

#[derive(ToSchema)]
pub struct LanHostPatch {
    pub label: Option<String>,
    /// Default login on this machine (letters, digits, `.`, `_`, `-`; up to 64)
    pub username: Option<String>,
    pub ssh_port: Option<i64>,
    /// Up to 2000 characters; empty clears
    pub notes: Option<String>,
    /// Replaces the set: lowercase letters, digits and `. _ - =`, starting with a letter or digit; at most 12
    pub labels: Option<Vec<String>>,
}

#[derive(ToSchema)]
pub struct LanScanRequest {
    /// Account on the device used for the scan; omitted = the tunnel's default
    pub username: Option<String>,
    /// Private CIDRs (at most 1024 addresses in total); omitted = the device's own networks
    #[schema(example = json!(["192.168.1.0/24"]))]
    pub subnets: Option<Vec<String>>,
    /// Ports to probe; omitted = 22, 80, 443, 445, 3389, 5900, 8080, 8443, 21118, 53, 554, 631, 5000, 5001, 8006, 8123, 9000, 9090, 9100
    pub ports: Option<Vec<i64>>,
    /// Send one `GET /` to each open web port (and read HTTPS certificates) to recognise the machine; default true
    pub identify: Option<bool>,
}

#[derive(ToSchema)]
pub struct LanOsRequest {
    /// The device account to run the ping / nmap as (default: the tunnel's default)
    pub username: Option<String>,
    /// Ask this port's SMB server for its NTLM info (default 445 when the last scan saw it open)
    pub smb_port: Option<i64>,
}

#[derive(ToSchema)]
pub struct LanFilesOpen {
    /// The device account to go through (default: the tunnel's default, else your only one)
    pub account: Option<String>,
    /// The account on the LAN host (default: the host's saved login)
    pub login: Option<String>,
    /// `telepy` (default: the tunnel's service key, then Telepy's shared key) | `password` | `credential`
    #[schema(example = "telepy")]
    pub auth: Option<String>,
    /// With `auth: password`; used to log in, never stored
    pub password: Option<String>,
    /// With `auth: credential`: a saved ssh login of yours bound to this host
    pub credential_id: Option<i64>,
}

#[derive(ToSchema)]
pub struct LanFilesSession {
    /// Goes where the account goes in the file manager's routes
    #[schema(example = "~0f3a9c…")]
    pub session: String,
    pub tunnel_id: i64,
    pub host_id: i64,
    pub address: String,
    pub ssh_port: i64,
    pub login: String,
    /// The device account it goes through
    pub account: String,
    /// How it logged in (`Telepy's key`, `a password`, `saved login '…'`)
    pub auth: String,
    /// The host key the LAN host showed (SHA256; not pinned, like the LAN terminal's hop)
    pub fingerprint: String,
    pub idle_secs: i64,
    pub closes_after_secs: i64,
}

#[derive(ToSchema)]
pub struct LanFilesList {
    pub sessions: Vec<LanFilesSession>,
    pub closes_after_secs: i64,
    pub per_person: i64,
}

#[derive(ToSchema)]
pub struct LanFilesClosed {
    pub closed: bool,
}

#[derive(ToSchema)]
pub struct LanError {
    pub error: String,
    #[schema(example = "lan_scan_running")]
    pub code: String,
}

#[derive(ToSchema)]
pub struct LanTopologyTunnel {
    pub id: i64,
    pub name: String,
    pub reverse_port: i64,
    /// Other devices of yours with the same public IP (at most 8); only among devices whose address you may see
    pub same_public_ip: Vec<LanPeerDevice>,
    /// null when the status source is unavailable
    pub online: Option<bool>,
    pub rtt_ms: Option<f64>,
    #[schema(example = "owner")]
    pub permission: String,
    pub can_scan: bool,
    pub can_edit: bool,
    /// Device accounts the user may use (the first hop of a jump)
    pub usernames: Vec<String>,
    pub default_username: Option<String>,
    /// The device's own addresses (public IP, LAN interfaces, hostname), as on the tunnel list; null for viewers without an allowed account
    pub endpoint: Option<TunnelEndpoint>,
    pub scan: Option<LanScanStatus>,
    pub hosts: Vec<LanHost>,
}

#[derive(ToSchema)]
pub struct LanTopology {
    pub tunnels: Vec<LanTopologyTunnel>,
}
