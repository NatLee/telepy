//! 資料存取層：針對 Django 既有表名的 SQL。所有 struct 的欄位名 = 資料表欄名。
//! Data-access layer over the Django-named tables. Struct fields mirror column names.

pub mod access_requests;
pub mod access_world;
pub mod api_calls;
pub mod api_tokens;
pub mod ai_audit;
pub mod audit_chain;
pub mod command_rules;
pub mod snippets;
#[cfg(test)]
pub mod sql_writes;
pub mod credentials;
pub mod device_install;
pub mod device_keys;
pub mod features;
pub mod group_shares;
pub mod groups;
pub mod health_acks;
pub mod join_tickets;
pub mod host_keys;
pub mod keys;
pub mod lan;
pub mod mfa;
pub mod notify_prefs;
pub mod push;
pub mod oauth;
pub mod oidc;
pub mod passwords;
pub mod periods;
pub mod pool;
pub mod registrations;
pub mod recordings;
pub mod retention;
pub mod schema;
pub mod scim;
pub mod server_stats;
pub mod settings;
pub mod sharing;
pub mod shell_history;
pub mod sign_ins;
pub mod terminal_profile;
pub mod terminal_scheme;
pub mod tunnel_endpoints;
pub mod tunnel_keys;
pub mod tunnel_sessions;
pub mod tunnel_tags;
pub mod tunnels;
pub mod upload_parts;
pub mod machines;
pub mod users;
pub mod web_sessions;
pub mod webhooks;

pub use pool::Db;
