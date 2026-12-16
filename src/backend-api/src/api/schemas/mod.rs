//! OpenAPI schema 型別：只用來產生文件（handler 仍回 `serde_json::Value`，形狀與這裡一致）。
//! Documentation-only schema types for the OpenAPI document; handlers keep returning JSON values.
//! 一個 API 區域一個檔案；這裡把全部 `pub use` 出去，`schemas::X` 的路徑照舊。
//! One file per API area; everything is re-exported here so `schemas::X` paths stay the same.

#![allow(dead_code)]

use utoipa::ToSchema;

mod common;
mod access;
mod ai;
mod api_tokens;
mod auth;
mod browser;
mod command_rules;
mod credentials;
mod desktop;
mod device_install;
mod device_keys;
mod groups;
mod health;
mod join;
mod lan;
mod mfa;
mod oauth;
mod oidc;
mod passwords;
mod proxy;
mod scripts;
mod sessions;
mod sftp;
mod sharing;
mod site_settings;
mod snippets;
mod tunnels;
mod user_keys;
mod users;
mod webhooks;

pub use common::*;
pub use access::*;
pub use ai::*;
pub use api_tokens::*;
pub use auth::*;
pub use browser::*;
pub use command_rules::*;
pub use credentials::*;
pub use desktop::*;
pub use device_install::*;
pub use device_keys::*;
pub use groups::*;
pub use health::*;
pub use join::*;
pub use lan::*;
pub use mfa::*;
pub use oauth::*;
pub use oidc::*;
pub use passwords::*;
pub use proxy::*;
pub use scripts::*;
pub use sessions::*;
pub use sftp::*;
pub use sharing::*;
pub use site_settings::*;
pub use snippets::*;
pub use tunnels::*;
pub use user_keys::*;
pub use users::*;
pub use webhooks::*;
