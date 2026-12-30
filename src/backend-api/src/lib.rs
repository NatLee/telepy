//! Telepy backend（Rust）：REST + WebSocket，取代 Django/DRF/Channels。
//! 模組對應見 docs/rust-migration-plan.md §5。

/// 不會 panic 的輸出（`out!` / `outln!` / `eout!` / `eoutln!`）；排第一個，後面的模組才看得到這些巨集。
/// Output that cannot panic; declared first so the modules after it see the macros.
#[macro_use]
pub mod out;

/// 發行版建置時蓋上的版本（`TELEPY_VERSION`，跟 CLI 同一個號碼）；本機建的沒有。
/// The version stamped on a release build (`TELEPY_VERSION`, the CLI's number); a local build has none.
pub const RELEASE: Option<&str> = option_env!("TELEPY_VERSION");
/// 對外報的版本：不是發行版的話，是 Cargo.toml 的 0.1.0（那不是發行版號）。
/// The version told to others; for a build that is no release, Cargo.toml's 0.1.0 (not a release number).
pub const VERSION: &str = match RELEASE {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

pub mod access_change;
pub mod access_recheck;
pub mod account_name;
pub mod ai;
pub mod api;
pub mod api_calls;
pub mod app;
pub mod app_manifest;
pub mod auth;
pub mod cache;
pub mod carriers;
pub mod client_ip;
pub mod command_rules;
pub mod config;
pub mod datasets;
pub mod db;
pub mod desktop;
pub mod device_facts;
pub mod device_info;
pub mod device_install;
pub mod device_keys;
pub mod doctor;
pub mod error;
pub mod expiry;
pub mod features;
pub mod gateway;
pub mod geoip;
pub mod group_shares;
pub mod hub;
pub mod import_keys;
pub mod join;
pub mod keygen;
pub mod lan;
pub mod mascot;
pub mod mcp;
pub mod mfa;
pub mod notify_prefs;
pub mod push;
pub mod queue;
pub mod monitor;
pub mod oui;
pub mod oauth;
pub mod password_rules;
pub mod oidc;
pub mod operation;
pub mod permissions;
pub mod ports;
pub mod presence;
pub mod proxy;
pub mod recording;
pub mod relay;
pub mod release_key;
pub mod remote_browser;
pub mod scim;
pub mod rustdesk;
pub mod scripts;
pub mod signin_limit;
pub mod secret_key;
pub mod server_settings;
pub mod session_audit;
pub mod shell_history;
pub mod terminal_detach;
pub mod terminal_watch;
pub mod sftp;
pub mod ssh;
pub mod ssh_host;
pub mod state;
pub mod step_up;
pub mod tokens;
pub mod tunnel_name;
pub mod tunnel_names_refused;
pub mod tunnel_service;
pub mod uploads;
pub mod util;
pub mod ways_in;
pub mod vault;
pub mod webhooks;
pub mod ws;

/// `release_key.rs` 跟 CLI 共用，兩邊都以 `crate::ssh_key` 找到 ssh-key crate。/ `release_key.rs` is shared with the CLI; both reach the ssh-key crate as `crate::ssh_key`.
pub use russh::keys::ssh_key;
