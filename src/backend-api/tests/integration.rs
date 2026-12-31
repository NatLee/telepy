//! 後端的整合測試全部編成這一支執行檔：每個 `tests/<name>.rs` 是一個 module，`common` 是共用的 helper。
//! 以前每個檔自己一支，各自連結整個 telepy_server 與依賴（一支 150–190 MB），全部建起來要幾十 GB。
//! 新增測試檔：在下面加一行 `mod <name>;`（`Cargo.toml` 有 `autotests = false`，不會自動找到）。
//! 只跑一個檔：`cargo test --test integration <name>::`（篩選是子字串比對：`auth_api::` 也會跑到 `oauth_api::`，
//! 要寫 `cargo test --test integration -- auth_api:: --skip oauth_api::`；`scripts/check --test <name>` 會自己加）。
//!
//! Every backend integration test is built into this one executable: each `tests/<name>.rs` is a module and `common`
//! holds the shared helpers. One executable per file used to link the whole of telepy_server and its dependencies
//! (150–190 MB each), tens of GB for the whole set. A new test file needs a `mod <name>;` line below (`Cargo.toml`
//! sets `autotests = false`, so nothing is found by itself). One file only: `cargo test --test integration <name>::`
//! (a filter matches anywhere in the path: `auth_api::` also runs `oauth_api::`: `cargo test --test integration -- auth_api:: --skip oauth_api::`;
//! `scripts/check --test <name>` adds it by itself). The tests of all files run in one process at the same time: no
//! test may change process-wide state (environment variables, the working directory) or count what other tests create.

mod common;

mod access_as_said;
mod access_loss;
mod access_requests;
mod account_names;
mod admin_log;
mod api_token_calls;
mod api_tokens;
mod app_manifest;
mod audit_chain;
mod audit_reseal;
mod auth_api;
mod carriers;
mod cli_account;
mod cli_admin;
mod command_rules;
mod create_users;
mod credentials_api;
mod datasets;
mod desktop_api;
mod device_install;
mod device_keys;
mod device_pool;
mod directory_log;
mod doctor;
mod every_write;
mod features;
mod file_transfers;
mod files_exec_fallback;
mod first_proof;
mod gateway_close;
mod gateway_greeting;
mod gateway_preauth;
mod gateway_ssh;
mod gateway_ws;
mod google_login;
mod group_shares;
mod groups;
mod health_ack;
mod host_keys;
mod import_user_keys;
mod join_api;
mod join_script;
mod key_expiry;
mod key_identified;
mod key_log;
mod lan_api;
mod lan_files;
mod lan_paths;
mod laptop_device_host_key;
mod leftovers;
mod live_sessions;
mod log_reads;
mod logs_api;
mod machine_identity;
mod machine_tokens;
mod mcp_api;
mod mcp_share;
mod mfa_api;
mod notify_prefs;
mod oauth_api;
mod oidc;
mod openapi;
mod output;
mod own_device_key;
mod passwords;
mod presence;
mod proxy_api;
mod proxy_protocol;
mod push;
mod registration;
mod rejoin_run;
mod relay_end;
mod remote_browser_api;
mod rest_api;
mod rustdesk_api;
mod secret_key;
mod server_stats;
mod session_events;
mod settings_env;
mod sftp_local;
mod sftp_ops;
mod share_by_token;
mod sharing_off;
mod shell_history;
mod sign_in_page;
mod sign_ins;
mod snippets;
mod socks_e2e;
mod ssh_check;
mod ssh_config_bulk;
mod ssh_topology;
mod step_up;
mod terminal_e2e;
mod terminal_recording;
mod terminal_watch;
mod timed_sharing;
mod tunnel_connections;
mod tunnel_create;
mod tunnel_delete;
mod tunnel_endpoint;
mod tunnel_left;
mod tunnel_health;
mod tunnel_identity;
mod tunnel_log;
mod tunnel_names;
mod tunnel_service_keys;
mod tunnel_tags;
mod waits;
mod ways_in;
mod web_sessions;
mod webhooks;
mod who_gets_what;
mod ws_api;
