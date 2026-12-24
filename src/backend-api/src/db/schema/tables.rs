//! 每張表的 CREATE TABLE（Django 的表名 / 欄名）；新安裝時建出缺的表。
//! Every table's CREATE TABLE (Django's table and column names); missing tables are created on a fresh install.

pub(super) const TABLES: &[(&str, &str)] = &[
    (
        "auth_user",
        r#"CREATE TABLE "auth_user" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "password" varchar(128) NOT NULL,
            "last_login" datetime NULL,
            "is_superuser" bool NOT NULL,
            "username" varchar(150) NOT NULL UNIQUE,
            "last_name" varchar(150) NOT NULL,
            "email" varchar(254) NOT NULL,
            "is_staff" bool NOT NULL,
            "is_active" bool NOT NULL,
            "date_joined" datetime NOT NULL,
            "first_name" varchar(150) NOT NULL
        )"#,
    ),
    (
        "social_account",
        r#"CREATE TABLE "social_account" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "provider" varchar(200) NOT NULL,
            "unique_id" varchar(200) NOT NULL,
            "user_id" integer NOT NULL REFERENCES "auth_user" ("id") DEFERRABLE INITIALLY DEFERRED
        )"#,
    ),
    (
        "authorized_keys_serviceauthorizedkeys",
        r#"CREATE TABLE "authorized_keys_serviceauthorizedkeys" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "service" varchar(128) NOT NULL UNIQUE,
            "key" varchar(19200) NOT NULL UNIQUE,
            "description" text NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    (
        "authorized_keys_reverseserverauthorizedkeys",
        r#"CREATE TABLE "authorized_keys_reverseserverauthorizedkeys" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "key" varchar(19200) NOT NULL UNIQUE,
            "created_at" datetime NOT NULL,
            "description" text NULL,
            "updated_at" datetime NOT NULL,
            "reverse_port" integer unsigned NOT NULL UNIQUE CHECK ("reverse_port" >= 0),
            "user_id" integer NOT NULL REFERENCES "auth_user" ("id") DEFERRABLE INITIALLY DEFERRED,
            "host_friendly_name" varchar(128) NOT NULL UNIQUE,
            "default_username_id" INTEGER NULL
        )"#,
    ),
    (
        "authorized_keys_reverseserverusernames",
        r#"CREATE TABLE "authorized_keys_reverseserverusernames" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "username" varchar(128) NOT NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL,
            "reverse_server_id" bigint NOT NULL REFERENCES "authorized_keys_reverseserverauthorizedkeys" ("id") DEFERRABLE INITIALLY DEFERRED,
            "user_id" integer NOT NULL REFERENCES "auth_user" ("id") DEFERRABLE INITIALLY DEFERRED
        )"#,
    ),
    (
        "authorized_keys_userauthorizedkeys",
        r#"CREATE TABLE "authorized_keys_userauthorizedkeys" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "key" varchar(19200) NOT NULL UNIQUE,
            "description" text NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL,
            "user_id" integer NOT NULL REFERENCES "auth_user" ("id") DEFERRABLE INITIALLY DEFERRED,
            "host_friendly_name" varchar(128) NOT NULL UNIQUE
        )"#,
    ),
    (
        "tunnels_tunnelsharing",
        r#"CREATE TABLE "tunnels_tunnelsharing" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "shared_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL,
            "shared_by_id" integer NOT NULL REFERENCES "auth_user" ("id") DEFERRABLE INITIALLY DEFERRED,
            "shared_with_id" integer NOT NULL REFERENCES "auth_user" ("id") DEFERRABLE INITIALLY DEFERRED,
            "tunnel_id" bigint NOT NULL REFERENCES "authorized_keys_reverseserverauthorizedkeys" ("id") DEFERRABLE INITIALLY DEFERRED,
            "permission_type" varchar(10) NOT NULL
        )"#,
    ),
    (
        "tunnels_tunnelsharingallowedusername",
        r#"CREATE TABLE "tunnels_tunnelsharingallowedusername" (
            "id" INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,
            "tunnel_sharing_id" INTEGER NOT NULL REFERENCES "tunnels_tunnelsharing"("id") ON DELETE CASCADE,
            "reverse_server_username_id" INTEGER NOT NULL REFERENCES "authorized_keys_reverseserverusernames"("id") ON DELETE CASCADE
        )"#,
    ),
    (
        "site_settings_sitesettings",
        r#"CREATE TABLE "site_settings_sitesettings" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "allow_registration" bool NOT NULL,
            "remote_browser_session_idle_timeout" integer NOT NULL DEFAULT 60
        )"#,
    ),
    (
        "user_management_usersettings",
        r#"CREATE TABLE "user_management_usersettings" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "language" varchar(8) NULL,
            "theme" varchar(8) NOT NULL DEFAULT 'system',
            "terminal_font_size" smallint unsigned NOT NULL DEFAULT 14 CHECK ("terminal_font_size" >= 0),
            "ui_scale" smallint unsigned NOT NULL DEFAULT 100,
            "terminal_font" varchar(32) NOT NULL DEFAULT 'hack',
            "terminal_scheme" varchar(32) NOT NULL DEFAULT 'telepy',
            "desktop_clipboard" varchar(16) NOT NULL DEFAULT 'both',
            "user_id" integer NOT NULL UNIQUE REFERENCES "auth_user" ("id") DEFERRABLE INITIALLY DEFERRED
        )"#,
    ),
    // Rust 自有：SSH gateway 事件（Logs 頁、/api/log/ssh；取代讀 sshd 的文字檔）。
    (
        "telepy_gateway_event",
        r#"CREATE TABLE "telepy_gateway_event" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "at" datetime NOT NULL,
            "event" varchar(32) NOT NULL,
            "peer" varchar(64) NULL,
            "port" integer NULL,
            "tunnel_id" integer NULL,
            "message" text NOT NULL
        )"#,
    ),
    // Rust 自有：remote-browser session 記錄（後端重啟後據此回收 kasm 側孤兒）。
    (
        "telepy_remote_browser_session",
        r#"CREATE TABLE "telepy_remote_browser_session" (
            "session_id" varchar(64) NOT NULL PRIMARY KEY,
            "server_id" integer NOT NULL,
            "kasm_session_id" varchar(64) NULL,
            "ws_port" integer NULL,
            "proxy_port" integer NULL,
            "created_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：OAuth 2.1（MCP 連接器）的 client（RFC 7591 動態註冊）與 grant（一次同意一列，refresh token 只存雜湊）。
    (
        "telepy_oauth_client",
        r#"CREATE TABLE "telepy_oauth_client" (
            "client_id" varchar(64) NOT NULL PRIMARY KEY,
            "client_secret_hash" varchar(64) NULL,
            "client_name" varchar(200) NOT NULL,
            "redirect_uris" text NOT NULL,
            "token_endpoint_auth_method" varchar(32) NOT NULL,
            "client_uri" varchar(2000) NULL,
            "logo_uri" varchar(2000) NULL,
            "created_at" datetime NOT NULL
        )"#,
    ),
    (
        "telepy_oauth_grant",
        r#"CREATE TABLE "telepy_oauth_grant" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "client_id" varchar(64) NOT NULL,
            "scope" varchar(256) NOT NULL,
            "tunnel_ids" text NULL,
            "resource" varchar(2000) NOT NULL,
            "refresh_token_hash" varchar(64) NULL UNIQUE,
            "refresh_expires_at" datetime NULL,
            "created_at" datetime NOT NULL,
            "last_used_at" datetime NULL,
            "revoked_at" datetime NULL
        )"#,
    ),
    // 輪替掉的 refresh token（只存雜湊）：舊的再出現 = 有人拿著外流的 token，整個 grant 撤銷（`api::oauth` 的 refresh）。
    // 留到 refresh token 的壽命過了為止。/ Refresh tokens that were rotated away (hash only): one showing up again
    // means a leaked token is in use, and the whole grant is revoked. Kept for a refresh token's lifetime.
    (
        "telepy_oauth_refresh_used",
        r#"CREATE TABLE "telepy_oauth_refresh_used" (
            "token_hash" varchar(64) NOT NULL PRIMARY KEY,
            "grant_id" integer NOT NULL,
            "rotated_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：個人 API token（祕密只存 SHA-256；scope、隧道限制、必填的到期時間）。/ Personal API tokens.
    (
        "telepy_api_token",
        r#"CREATE TABLE "telepy_api_token" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "name" varchar(100) NOT NULL,
            "prefix" varchar(16) NOT NULL,
            "token_hash" varchar(64) NOT NULL UNIQUE,
            "scope" varchar(256) NOT NULL,
            "tunnel_ids" text NULL,
            "expires_at" datetime NOT NULL,
            "created_at" datetime NOT NULL,
            "last_used_at" datetime NULL,
            "last_used_ip" varchar(64) NULL,
            "revoked_at" datetime NULL
        )"#,
    ),
    // Rust 自有：OIDC 單一登入的身分提供者（client secret 用 vault 封存，AAD `telepy-oidc-provider:<id>`）。
    // 連結存在 social_account：provider = `oidc:<id>`（用 id 不用代號，改代號不會斷）、unique_id = sub。
    // OIDC sign-in providers (client secret sealed, AAD `telepy-oidc-provider:<id>`). Links live in social_account as
    // provider `oidc:<id>` (the id, so renaming the slug keeps them) and unique_id = sub.
    // Rust 自有：通道 token 的身分。每把通道 token 有一個不能登入的 auth_user 列（稽核、session、指令規則全部
    // 以 user id 為鍵，所以它得是一個「使用者」），這張表說它屬於哪條隧道、只能用哪個 OS 帳號、誰建立的。
    // 有列在這裡的 user id 一律不是「人」：使用者清單、選人、計數都要排除（`db::users` 的清單函式已排除）。
    // The identity behind a tunnel token: one non-login auth_user row per token (audit, sessions and command rules all
    // key on a user id), tied here to its one tunnel, its one OS account and its creator. A user id listed here is
    // never a person: lists, pickers and counts leave it out (the `db::users` list functions do).
    (
        "telepy_machine_identity",
        r#"CREATE TABLE "telepy_machine_identity" (
            "user_id" integer NOT NULL PRIMARY KEY,
            "tunnel_id" integer NOT NULL,
            "account" varchar(150) NOT NULL,
            "created_by" integer NULL,
            "created_at" datetime NOT NULL
        )"#,
    ),
    (
        "telepy_oidc_provider",
        r#"CREATE TABLE "telepy_oidc_provider" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "slug" varchar(32) NOT NULL UNIQUE,
            "name" varchar(64) NOT NULL,
            "issuer" varchar(512) NOT NULL,
            "client_id" varchar(256) NOT NULL,
            "client_secret" text NOT NULL DEFAULT '',
            "scopes" varchar(256) NOT NULL DEFAULT 'openid email profile',
            "username_from" varchar(32) NOT NULL DEFAULT 'email',
            "allowed_domains" varchar(1024) NOT NULL DEFAULT '',
            "create_users" bool NOT NULL DEFAULT 1,
            "link_by_email" bool NOT NULL DEFAULT 0,
            "enabled" bool NOT NULL DEFAULT 1,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // 身分提供者的群組 → Telepy 角色（管理員或功能權限的使用者群組）。/ Provider group → Telepy role rules.
    (
        "telepy_oidc_group_rule",
        r#"CREATE TABLE "telepy_oidc_group_rule" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "provider_id" integer NOT NULL,
            "idp_group" varchar(256) NOT NULL,
            "target" varchar(16) NOT NULL,
            "group_id" integer NULL
        )"#,
    ),
    // 用單一登入開的網頁登入：哪個身分提供者、id_token（vault 封存，AAD `telepy-oidc-session:<sid>`），登出時給身分提供者當提示。
    // Web sign-ins made through single sign-on: the provider and the id_token (sealed), the hint for signing out there too.
    (
        "telepy_oidc_session",
        r#"CREATE TABLE "telepy_oidc_session" (
            "session_id" integer NOT NULL PRIMARY KEY,
            "provider_id" integer NOT NULL,
            "id_token" text NOT NULL,
            "created_at" datetime NOT NULL
        )"#,
    ),
    // SCIM 帳號同步：身分提供者建立 / 管理的帳號（userName、externalId 原樣記著；DELETE 之後 deleted = 1）。
    // SCIM provisioning: accounts a provider created and manages (userName / externalId kept as sent; deleted after DELETE).
    (
        "telepy_scim_user",
        r#"CREATE TABLE "telepy_scim_user" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "provider_id" integer NOT NULL,
            "user_id" integer NOT NULL,
            "user_name" varchar(256) NOT NULL,
            "external_id" varchar(256) NULL,
            "display_name" varchar(256) NULL,
            "deleted" bool NOT NULL DEFAULT 0,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // 分享給使用者群組：權限、期限；成員各自拿到一筆「經由群組」的分享（`tunnels_tunnelsharing.group_share_id`）。
    // A tunnel shared with a user group: permission, end; each member gets a share row marked with this id.
    (
        "telepy_group_share",
        r#"CREATE TABLE "telepy_group_share" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "group_id" integer NOT NULL,
            "shared_by_id" integer NULL,
            "permission_type" varchar(10) NOT NULL,
            "expires_at" datetime NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // 群組分享可以用的登入帳號（`authorized_keys_reverseserverusernames` 的 id）。/ The accounts a group share allows.
    (
        "telepy_group_share_username",
        r#"CREATE TABLE "telepy_group_share_username" (
            "group_share_id" integer NOT NULL,
            "username_id" integer NOT NULL,
            PRIMARY KEY ("group_share_id", "username_id")
        )"#,
    ),
    // SCIM 群組 → 功能權限的使用者群組。/ SCIM groups → Feature-permissions user groups.
    (
        "telepy_scim_group",
        r#"CREATE TABLE "telepy_scim_group" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "provider_id" integer NOT NULL,
            "group_id" integer NOT NULL,
            "external_id" varchar(256) NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // 身分提供者給過誰什麼（之後只拿掉這裡記著的；手動給的不動）。/ What a provider granted (only these are ever taken away).
    (
        "telepy_oidc_grant",
        r#"CREATE TABLE "telepy_oidc_grant" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "provider_id" integer NOT NULL,
            "user_id" integer NOT NULL,
            "target" varchar(16) NOT NULL,
            "group_id" integer NULL,
            "created_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：兩步驟驗證（TOTP secret 加密存放、passkey、復原碼只存雜湊）。/ Two-factor login.
    (
        "telepy_user_mfa",
        r#"CREATE TABLE "telepy_user_mfa" (
            "user_id" integer NOT NULL PRIMARY KEY,
            "webauthn_user_id" varchar(36) NOT NULL UNIQUE,
            "totp_secret" text NULL,
            "totp_pending_secret" text NULL,
            "totp_enabled_at" datetime NULL,
            "totp_last_step" integer NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    (
        "telepy_passkey",
        r#"CREATE TABLE "telepy_passkey" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "name" varchar(100) NOT NULL,
            "credential_id" varchar(1400) NOT NULL UNIQUE,
            "passkey" text NOT NULL,
            "created_at" datetime NOT NULL,
            "last_used_at" datetime NULL
        )"#,
    ),
    (
        "telepy_recovery_code",
        r#"CREATE TABLE "telepy_recovery_code" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "code_hash" varchar(64) NOT NULL,
            "used_at" datetime NULL,
            "created_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：隧道背後的區網主機（跳板機表，#20）。/ LAN hosts behind a tunnel (jump-host table).
    (
        "telepy_lan_host",
        r#"CREATE TABLE "telepy_lan_host" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "address" varchar(255) NOT NULL,
            "hostname" varchar(255) NULL,
            "mac" varchar(32) NULL,
            "open_ports" text NOT NULL DEFAULT '[]',
            "ssh_banner" varchar(255) NULL,
            "label" varchar(100) NULL,
            "username" varchar(128) NULL,
            "ssh_port" integer NOT NULL DEFAULT 22,
            "source" varchar(16) NOT NULL,
            "first_seen" datetime NULL,
            "last_seen" datetime NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // 定時重掃：每條隧道一組，照設定的人的身分、用存下來的參數。/ Scheduled rescans: one per tunnel, run as whoever set it.
    (
        "telepy_lan_schedule",
        r#"CREATE TABLE "telepy_lan_schedule" (
            "tunnel_id" integer NOT NULL PRIMARY KEY,
            "user_id" integer NOT NULL,
            "every_secs" integer NOT NULL,
            "username" varchar(150) NULL,
            "subnets" text NULL,
            "ports" text NULL,
            "identify" bool NOT NULL DEFAULT 1,
            "next_at" datetime NOT NULL,
            "last_at" datetime NULL,
            "last_error" text NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // 有人在注意的區網主機（每人每台一列）：掃描發現它不見、回來或 port 變了就通知他。/ Hosts someone watches.
    (
        "telepy_lan_watch",
        r#"CREATE TABLE "telepy_lan_watch" (
            "user_id" integer NOT NULL,
            "host_id" integer NOT NULL,
            "created_at" datetime NOT NULL,
            PRIMARY KEY ("user_id", "host_id")
        )"#,
    ),
    // 每條隧道最近一次區網掃描的整體結果：網段、預設閘道、什麼時候、跟前一次比變了什麼。/ A tunnel's last LAN scan as a whole.
    (
        "telepy_lan_meta",
        r#"CREATE TABLE "telepy_lan_meta" (
            "tunnel_id" integer NOT NULL PRIMARY KEY,
            "networks" text NOT NULL DEFAULT '[]',
            "gateway" varchar(64) NULL,
            "scanned_at" datetime NULL,
            "changes" text NULL
        )"#,
    ),
    // Rust 自有：MCP（AI）tool call 的稽核紀錄。/ Audit trail of MCP tool calls.
    (
        "telepy_ai_audit_event",
        r#"CREATE TABLE "telepy_ai_audit_event" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "at" datetime NOT NULL,
            "user_id" integer NOT NULL,
            "grant_id" integer NULL,
            "client_name" varchar(200) NOT NULL,
            "tool" varchar(64) NOT NULL,
            "tunnel_id" integer NULL,
            "session_id" varchar(64) NULL,
            "target_username" varchar(128) NULL,
            "detail" text NULL,
            "ok" bool NOT NULL,
            "exit_code" integer NULL,
            "duration_ms" integer NULL,
            "bytes_out" integer NULL,
            "error" text NULL,
            "ip" varchar(64) NULL
        )"#,
    ),
    // Rust 自有：每條隧道最後一次連上 gateway 的公網 IP（一條隧道一列、覆寫；隧道刪除時一起刪）。
    // Last known public IP per tunnel (one overwritten row each, deleted with the tunnel).
    (
        "telepy_tunnel_endpoint",
        r#"CREATE TABLE "telepy_tunnel_endpoint" (
            "tunnel_id" integer NOT NULL PRIMARY KEY,
            "ip" varchar(64) NOT NULL,
            "connected_at" datetime NOT NULL,
            "last_seen_at" datetime NOT NULL,
            "previous_ip" varchar(64) NULL,
            "changed_at" datetime NULL,
            "public_ip" varchar(64) NULL,
            "public_source" varchar(16) NULL,
            "lan" text NULL,
            "hostname" varchar(255) NULL,
            "probed_at" datetime NULL,
            "probe_error" text NULL,
            "facts" text NULL,
            "facts_at" datetime NULL
        )"#,
    ),
    // Rust 自有：隧道連線紀錄（一個 forward 一列），給連線紀錄與在線率。/ Connection history, one row per forward.
    (
        "telepy_tunnel_session",
        r#"CREATE TABLE "telepy_tunnel_session" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "ip" varchar(64) NOT NULL,
            "connected_at" datetime NOT NULL,
            "disconnected_at" datetime NULL
        )"#,
    ),
    // Rust 自有：檔案管理分段上傳在裝置上的暫存檔（Telepy 自己放的才記；完成 / 取消就刪，閒置太久由背景清掉）。
    // Part files of uploads in progress on devices (only Telepy's own; removed when done / cancelled, or when idle).
    (
        "telepy_upload_part",
        r#"CREATE TABLE "telepy_upload_part" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "username" varchar(64) NOT NULL,
            "user_id" integer NOT NULL,
            "upload" varchar(64) NOT NULL,
            "target" text NOT NULL,
            "part_path" text NOT NULL,
            "total" integer NOT NULL,
            "received" integer NOT NULL DEFAULT 0,
            "local_name" text NULL,
            "local_modified" integer NULL,
            "lease" varchar(64) NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL,
            UNIQUE ("tunnel_id", "username", "part_path")
        )"#,
    ),
    // Rust 自有：每個使用者自己的隧道釘選。/ Per-user tunnel pins.
    (
        "telepy_tunnel_pin",
        r#"CREATE TABLE "telepy_tunnel_pin" (
            "user_id" integer NOT NULL,
            "tunnel_id" integer NOT NULL,
            "created_at" datetime NOT NULL,
            PRIMARY KEY ("user_id", "tunnel_id")
        )"#,
    ),
    // Rust 自有：存取申請——被分享的人要求某些帳號或更高權限一段時間，由 owner / ADMIN 核准。
    // Access requests: a sharee asks for accounts or a higher permission for a while; the owner / an ADMIN decides.
    (
        "telepy_access_request",
        r#"CREATE TABLE "telepy_access_request" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "requester_id" integer NOT NULL,
            "username_ids" text NOT NULL,
            "permission" varchar(10) NULL,
            "duration_secs" integer NOT NULL,
            "reason" text NOT NULL,
            "status" varchar(16) NOT NULL,
            "created_at" datetime NOT NULL,
            "decided_by_id" integer NULL,
            "decided_at" datetime NULL,
            "ends_at" datetime NULL
        )"#,
    ),
    // Rust 自有：網頁終端機錄影（asciicast v2 檔放在 DATA_DIR/recordings；這裡是索引）。
    // Web terminal recordings (asciicast v2 files under DATA_DIR/recordings; this is the index).
    (
        "telepy_terminal_recording",
        r#"CREATE TABLE "telepy_terminal_recording" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "user_id" integer NOT NULL,
            "username" varchar(150) NOT NULL,
            "os_user" varchar(150) NOT NULL,
            "lan_host" varchar(255) NULL,
            "file" varchar(255) NOT NULL,
            "started_at" datetime NOT NULL,
            "ended_at" datetime NULL,
            "duration_ms" integer NOT NULL DEFAULT 0,
            "bytes" integer NOT NULL DEFAULT 0,
            "truncated" bool NOT NULL DEFAULT 0
        )"#,
    ),
    // Rust 自有：指令規則（網頁終端機與 MCP agent 的指令；tunnel_id NULL = 全站）。
    // Command rules for the web terminal and MCP agents (NULL tunnel_id = site-wide).
    (
        "telepy_command_rule",
        r#"CREATE TABLE "telepy_command_rule" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NULL,
            "action" varchar(16) NOT NULL,
            "kind" varchar(16) NOT NULL,
            "pattern" text NOT NULL,
            "who" varchar(16) NOT NULL,
            "via" varchar(16) NOT NULL,
            "note" text NOT NULL,
            "enabled" bool NOT NULL DEFAULT 1,
            "created_by_id" integer NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：指令規則套用的隧道（`all_tunnels` = 0 的規則才有）。/ The tunnels a command rule is limited to.
    (
        "telepy_command_rule_target",
        r#"CREATE TABLE "telepy_command_rule_target" (
            "rule_id" integer NOT NULL,
            "tunnel_id" integer NOT NULL,
            PRIMARY KEY ("rule_id", "tunnel_id")
        )"#,
    ),
    // Rust 自有：某人對一條規則的覆寫（`off` = 隧道的 owner / ADMIN 在自己管的隧道上關掉一條「允許覆寫」的全站規則；
    // `mute` = 自己靜音一條「提醒」規則）；隧道清單在 `telepy_command_rule_override_target`（`all_tunnels` = 0 才有）。
    // Someone's override of a rule (`off` = an owner / ADMIN turns an overridable site rule off on tunnels they manage;
    // `mute` = muting a reminder rule for yourself); the tunnels are in `telepy_command_rule_override_target`.
    (
        "telepy_command_rule_override",
        r#"CREATE TABLE "telepy_command_rule_override" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "rule_id" integer NOT NULL,
            "user_id" integer NOT NULL,
            "kind" varchar(8) NOT NULL,
            "all_tunnels" bool NOT NULL DEFAULT 1,
            "created_at" datetime NOT NULL
        )"#,
    ),
    (
        "telepy_command_rule_override_target",
        r#"CREATE TABLE "telepy_command_rule_override_target" (
            "override_id" integer NOT NULL,
            "tunnel_id" integer NOT NULL,
            PRIMARY KEY ("override_id", "tunnel_id")
        )"#,
    ),
    // Rust 自有：工具箱的指令片段（scope user = 某人的、tunnel = 某條隧道的、site = 全站）。
    // Toolbox command snippets (scope user = someone's own, tunnel = one tunnel's, site = site-wide).
    (
        "telepy_snippet",
        r#"CREATE TABLE "telepy_snippet" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "scope" varchar(8) NOT NULL,
            "user_id" integer NULL,
            "tunnel_id" integer NULL,
            "name" varchar(60) NOT NULL,
            "command" text NOT NULL,
            "description" text NOT NULL,
            "variables" text NOT NULL,
            "confirm" bool NOT NULL DEFAULT 0,
            "sort_order" integer NOT NULL DEFAULT 0,
            "use_count" integer NOT NULL DEFAULT 0,
            "last_used_at" datetime NULL,
            "created_by_id" integer NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：被規則擋下或送去核准的指令（誰、哪裡、哪條規則、結果）。
    // Commands a rule blocked or held for approval (who, where, which rule, outcome).
    (
        "telepy_command_event",
        r#"CREATE TABLE "telepy_command_event" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "user_id" integer NOT NULL,
            "username" varchar(150) NOT NULL,
            "source" varchar(16) NOT NULL,
            "client" varchar(255) NULL,
            "grant_id" integer NULL,
            "session_ref" varchar(64) NULL,
            "account" varchar(150) NOT NULL,
            "lan_host" varchar(255) NULL,
            "command" text NOT NULL,
            "rule_id" integer NULL,
            "rule_pattern" text NOT NULL,
            "rule_kind" varchar(16) NOT NULL,
            "rule_scope" varchar(16) NOT NULL,
            "rule_note" text NOT NULL,
            "status" varchar(16) NOT NULL,
            "created_at" datetime NOT NULL,
            "expires_at" datetime NULL,
            "decided_by_id" integer NULL,
            "decided_by" varchar(150) NULL,
            "decided_at" datetime NULL,
            "reason" text NOT NULL,
            "used_at" datetime NULL
        )"#,
    ),
    // Rust 自有：隧道標籤（所有看得到隧道的人共用）。/ Tunnel labels, shared by everyone who sees the tunnel.
    (
        "telepy_tunnel_label",
        r#"CREATE TABLE "telepy_tunnel_label" (
            "tunnel_id" integer NOT NULL,
            "label" varchar(32) NOT NULL,
            PRIMARY KEY ("tunnel_id", "label")
        )"#,
    ),
    // Rust 自有：通道群組——每個人自己的資料夾（一條通道在一個人那裡最多屬於一組）；見 db/groups.rs。
    // Tunnel groups: personal folders (a tunnel is in at most one of a person's groups); see db/groups.rs.
    (
        "telepy_tunnel_group",
        r#"CREATE TABLE "telepy_tunnel_group" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "name" varchar(48) NOT NULL,
            "position" integer NOT NULL DEFAULT 0,
            "created_at" datetime NOT NULL,
            UNIQUE ("user_id", "name")
        )"#,
    ),
    (
        "telepy_tunnel_group_member",
        r#"CREATE TABLE "telepy_tunnel_group_member" (
            "user_id" integer NOT NULL,
            "tunnel_id" integer NOT NULL,
            "group_id" integer NOT NULL,
            "created_at" datetime NOT NULL,
            PRIMARY KEY ("user_id", "tunnel_id")
        )"#,
    ),
    // Rust 自有：金鑰群組——自己的金鑰分組（一把金鑰最多一組），整組授予通道或通道群組。
    // Key groups: a person's own keys in groups, granted as a unit to tunnels or tunnel groups. A key may be in several groups
    // (`telepy_key_group_membership`, since 2026-12-15); `telepy_key_group_member` is the older one-group-per-key table (kept in step with each key's first group by `db::groups`, so an older build still finds the groups after a rollback), read
    // once by the `KEY_GROUPS_MANY` data migration and no longer used.
    (
        "telepy_key_group",
        r#"CREATE TABLE "telepy_key_group" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "name" varchar(48) NOT NULL,
            "created_at" datetime NOT NULL,
            UNIQUE ("user_id", "name")
        )"#,
    ),
    (
        "telepy_key_group_member",
        r#"CREATE TABLE "telepy_key_group_member" (
            "user_key_id" integer NOT NULL PRIMARY KEY,
            "group_id" integer NOT NULL,
            "created_at" datetime NOT NULL
        )"#,
    ),
    // 金鑰 ↔ 金鑰群組，多對多：一把金鑰可以在好幾個群組裡。/ Keys ↔ key groups, many-to-many: a key may be in several groups.
    (
        "telepy_key_group_membership",
        r#"CREATE TABLE "telepy_key_group_membership" (
            "user_key_id" integer NOT NULL,
            "group_id" integer NOT NULL,
            "created_at" datetime NOT NULL,
            PRIMARY KEY ("user_key_id", "group_id")
        )"#,
    ),
    // 授予：金鑰群組 → 一條通道（`tunnel_id`）或自己的一個通道群組（`tunnel_group_id`），兩者只有一個；
    // `accounts` = 只裝到這些帳號名稱（JSON；NULL = 每個允許的帳號）。
    // A grant: key group → one tunnel or one of the owner's tunnel groups (exactly one is set); `accounts` = account
    // names to limit it to (JSON; NULL = every allowed account).
    (
        "telepy_key_group_grant",
        r#"CREATE TABLE "telepy_key_group_grant" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "key_group_id" integer NOT NULL,
            "tunnel_id" integer NULL,
            "tunnel_group_id" integer NULL,
            "accounts" text NULL,
            "created_at" datetime NOT NULL,
            UNIQUE ("key_group_id", "tunnel_id"),
            UNIQUE ("key_group_id", "tunnel_group_id")
        )"#,
    ),
    // Rust 自有：裝置金鑰清單——哪些使用者金鑰要裝進這台裝置（依擁有者允許的 OS 帳號）。
    // Device key lists: which user keys Telepy installs on a device (into the owner's allowed accounts).
    (
        "telepy_device_key",
        r#"CREATE TABLE "telepy_device_key" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "user_key_id" integer NOT NULL,
            "user_id" integer NOT NULL,
            "added_by_id" integer NOT NULL,
            "created_at" datetime NOT NULL,
            UNIQUE ("tunnel_id", "user_key_id")
        )"#,
    ),
    // Rust 自有：Telepy 實際寫進裝置 authorized_keys 的金鑰（只移除自己裝過的）。
    // Keys Telepy wrote into a device account's authorized_keys (it only ever removes these).
    (
        "telepy_device_key_installed",
        r#"CREATE TABLE "telepy_device_key_installed" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "username" varchar(128) NOT NULL,
            "key_bare" text NOT NULL,
            "fingerprint" varchar(128) NOT NULL,
            "user_key_id" integer NULL,
            "user_id" integer NULL,
            "installed_at" datetime NOT NULL,
            UNIQUE ("tunnel_id", "username", "key_bare")
        )"#,
    ),
    // Rust 自有：每台裝置每個 OS 帳號最近一次同步的結果。/ Last sync result per device account.
    (
        "telepy_device_key_sync",
        r#"CREATE TABLE "telepy_device_key_sync" (
            "tunnel_id" integer NOT NULL,
            "username" varchar(128) NOT NULL,
            "ok" bool NOT NULL,
            "error" text NULL,
            "synced_at" datetime NOT NULL,
            PRIMARY KEY ("tunnel_id", "username")
        )"#,
    ),
    // Rust 自有：留在共用金鑰檔裡、名下帳號已經不讀那個檔的金鑰（帳號不再是 Windows 管理員）。下一次有管理員帳號同步那個檔
    // 就把沒人要的拿掉（`device_keys::sync_unit`）。/ Keys left in a shared key file by an account that no longer reads it
    // (it stopped being a Windows administrator). The next sync of that file by an administrator account takes out the
    // ones nobody wants.
    // Rust 自有：每條通道的裝置最後一次成功的平台探測（是不是 Windows）。探測失敗不改它；通道刪除時一併刪（#734）。
    // The last successful platform probe of each tunnel's device (Windows or not). A failed probe never changes it;
    // deleted with the tunnel (#734).
    (
        "telepy_device_platform",
        r#"CREATE TABLE "telepy_device_platform" (
            "tunnel_id" integer NOT NULL PRIMARY KEY,
            "windows" bool NOT NULL,
            "probed_at" datetime NOT NULL
        )"#,
    ),
    (
        "telepy_device_key_stranded",
        r#"CREATE TABLE "telepy_device_key_stranded" (
            "tunnel_id" integer NOT NULL,
            "file" text NOT NULL,
            "key_bare" text NOT NULL,
            "fingerprint" varchar(128) NOT NULL,
            "username" varchar(128) NOT NULL,
            "user_id" integer NULL,
            "created_at" datetime NOT NULL,
            PRIMARY KEY ("tunnel_id", "file", "key_bare")
        )"#,
    ),
    // Rust 自有：從裝置帳號的 authorized_keys 批次移除的行（7 天內可還原）。/ Lines removed from a device account's
    // authorized_keys by hand, kept 7 days so the removal can be undone.
    (
        "telepy_device_key_removal",
        r#"CREATE TABLE "telepy_device_key_removal" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "username" varchar(128) NOT NULL,
            "lines" text NOT NULL,
            "keys" integer NOT NULL,
            "removed_by_id" integer NOT NULL,
            "removed_by" varchar(150) NOT NULL,
            "removed_at" datetime NOT NULL,
            "restored_at" datetime NULL
        )"#,
    ),
    // Rust 自有：登入紀錄（成功與失敗；帶 IP，保留 90 天）。/ Sign-in history (carries IPs; 90 days).
    (
        "telepy_sign_in_event",
        r#"CREATE TABLE "telepy_sign_in_event" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "at" datetime NOT NULL,
            "user_id" integer NOT NULL,
            "ok" bool NOT NULL,
            "method" varchar(32) NOT NULL,
            "second_factor" varchar(32) NULL,
            "ip" varchar(64) NULL,
            "user_agent" varchar(512) NULL,
            "reason" varchar(64) NULL
        )"#,
    ),
    // Rust 自有：稽核雜湊鏈的錨點——prune（被刪的最新一列）與 checkpoint（寫到外部檔的鏈頭）。
    // Audit hash-chain anchors: prune (newest deleted row) and checkpoint (head written to the anchors file).
    (
        "telepy_audit_anchor",
        r#"CREATE TABLE "telepy_audit_anchor" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "at" datetime NOT NULL,
            "table_name" varchar(64) NOT NULL,
            "kind" varchar(16) NOT NULL,
            "row_id" integer NOT NULL,
            "row_hash" varchar(64) NULL
        )"#,
    ),
    // Rust 自有：審計鏈的重新封存紀錄（每次每張表一列；同一次共用 reseal_id，錨點檔有同 id 的 reseal 行才算數）。
    // 見 db/audit_chain.rs `reseal`。永久保留（很少）。
    // Re-seals of the audit chain, one row per table and time (the tables of one re-seal share reseal_id; it only
    // counts with the matching reseal line in the anchors file). See db/audit_chain.rs `reseal`. Kept for good.
    (
        "telepy_audit_reseal",
        r#"CREATE TABLE "telepy_audit_reseal" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "reseal_id" TEXT NOT NULL,
            "at" TEXT NOT NULL,
            "table_name" TEXT NOT NULL,
            "row_id" INTEGER NOT NULL,
            "row_hash" TEXT NULL,
            "rehashed" INTEGER NOT NULL,
            "from_row" INTEGER NULL,
            "retired" INTEGER NOT NULL,
            "problem" TEXT NOT NULL,
            "user_id" INTEGER NULL,
            "username" TEXT NOT NULL,
            "note" TEXT NOT NULL
        )"#,
    ),
    // Rust 自有：某使用者對某條隧道的終端機外觀覆寫（字型 / 字級 / 配色）；NULL 欄位 = 跟隨
    // user_management_usersettings 的個人預設。隧道刪除時一併刪（db::tunnels::delete_and）。
    // Per-user terminal appearance override for one tunnel (font / size / colour scheme); a NULL field
    // inherits the personal default in user_management_usersettings. Deleted with the tunnel.
    (
        "telepy_terminal_profile",
        r#"CREATE TABLE "telepy_terminal_profile" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "tunnel_id" integer NOT NULL,
            "font" varchar(32) NULL,
            "font_size" smallint NULL,
            "scheme" varchar(32) NULL,
            "bold" varchar(8) NULL,
            "ligatures" bool NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：某使用者在某條隧道上「連線中打的指令不寫進 shell 歷史檔」的個人覆寫（mode = keep / skip）；
    // 沒有列 = 跟隨 user_management_usersettings.shell_history。隧道刪除時一併刪（db::tunnels::delete_and）。
    // Per-user override of "keep this connection's commands out of the shell history" for one tunnel (keep / skip);
    // no row = the personal default in user_management_usersettings.shell_history. Deleted with the tunnel.
    (
        "telepy_shell_history_pref",
        r#"CREATE TABLE "telepy_shell_history_pref" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "tunnel_id" integer NOT NULL,
            "mode" varchar(8) NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：使用者自訂的終端機配色（colors = JSON：前景 / 背景 / 游標 / 選取 + 16 色 ANSI，都是 #rrggbb）。
    // scheme_id 是 API 上的 id（`custom-<8 hex>`），存在 terminal_scheme / 每條隧道的覆寫裡；刪掉後前端回到預設配色。
    // User-defined terminal colour schemes (colors = JSON: foreground / background / cursor / selection + the 16 ANSI
    // colours, all #rrggbb). scheme_id is the API id (`custom-<8 hex>`) referenced by terminal_scheme and per-tunnel
    // overrides; once deleted the frontend falls back to the default scheme.
    (
        "telepy_terminal_scheme",
        r#"CREATE TABLE "telepy_terminal_scheme" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "scheme_id" varchar(32) NOT NULL UNIQUE,
            "name" varchar(40) NOT NULL,
            "colors" text NOT NULL,
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：站內通知偏好（見 notify_prefs.rs）。全站預設：每個事件 × 管道（toast / desktop）一列，
    // enabled NULL = 內建（開），locked = 管理員強制（使用者不能關）。個人的：只存有覆寫的。靜音：每人每條隧道一列。
    // In-app notification preferences (see notify_prefs.rs): site defaults per event × channel (enabled NULL =
    // built-in on, locked = enforced), personal overrides only where set, and per-person tunnel mutes.
    (
        "telepy_notify_default",
        r#"CREATE TABLE "telepy_notify_default" (
            "event" varchar(64) NOT NULL,
            "channel" varchar(16) NOT NULL,
            "enabled" bool NULL,
            "locked" bool NOT NULL DEFAULT 0,
            "updated_at" datetime NOT NULL,
            PRIMARY KEY ("event", "channel")
        )"#,
    ),
    // Rust 自有：管理員對「伺服器狀態」某項 ⚠ / ✗ 的確認（每項一筆；指紋不同 = 問題變了，確認不再算）。見 db/health_acks.rs。
    // An admin's acknowledgement of a Server health warning / failure (one per check; a different fingerprint =
    // the problem changed and the acknowledgement no longer counts). See db/health_acks.rs.
    (
        "telepy_health_ack",
        r#"CREATE TABLE "telepy_health_ack" (
            "check_id" TEXT NOT NULL PRIMARY KEY,
            "fingerprint" TEXT NOT NULL,
            "status" TEXT NOT NULL,
            "note" TEXT NOT NULL,
            "user_id" INTEGER NULL,
            "username" TEXT NOT NULL,
            "at" TEXT NOT NULL
        )"#,
    ),
    (
        "telepy_notify_pref",
        r#"CREATE TABLE "telepy_notify_pref" (
            "user_id" integer NOT NULL,
            "event" varchar(64) NOT NULL,
            "channel" varchar(16) NOT NULL,
            "enabled" bool NOT NULL,
            "updated_at" datetime NOT NULL,
            PRIMARY KEY ("user_id", "event", "channel")
        )"#,
    ),
    (
        "telepy_notify_tunnel_mute",
        r#"CREATE TABLE "telepy_notify_tunnel_mute" (
            "user_id" integer NOT NULL,
            "tunnel_id" integer NOT NULL,
            "scope" varchar(16) NOT NULL,
            "created_at" datetime NOT NULL,
            PRIMARY KEY ("user_id", "tunnel_id")
        )"#,
    ),
    // Rust 自有：推播訂閱（每台瀏覽器一筆，綁在開它的網頁登入上）；見 db/push.rs。
    // Push subscriptions (one per browser, bound to the web sign-in that made it); see db/push.rs.
    (
        "telepy_push_subscription",
        r#"CREATE TABLE "telepy_push_subscription" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "session_id" integer NOT NULL,
            "endpoint" varchar(1024) NOT NULL UNIQUE,
            "p256dh" varchar(128) NOT NULL,
            "auth" varchar(64) NOT NULL,
            "lang" varchar(8) NOT NULL,
            "details" bool NOT NULL DEFAULT 0,
            "user_agent" varchar(256) NOT NULL DEFAULT '',
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL,
            "last_success_at" datetime NULL,
            "last_error" varchar(300) NULL,
            "last_error_at" datetime NULL
        )"#,
    ),
    // Rust 自有：網頁登入 session（refresh token 的 sid）；見 db/web_sessions.rs。
    // Web sign-in sessions (the refresh token's sid); see db/web_sessions.rs.
    (
        "telepy_web_session",
        r#"CREATE TABLE "telepy_web_session" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "jti" varchar(32) NOT NULL,
            "prev_jti" varchar(32) NULL,
            "rotated_at" datetime NOT NULL,
            "created_at" datetime NOT NULL,
            "last_used_at" datetime NOT NULL,
            "expires_at" datetime NOT NULL,
            "revoked_at" datetime NULL,
            "revoked_reason" varchar(16) NULL,
            "ip" varchar(45) NULL,
            "user_agent" varchar(256) NULL
        )"#,
    ),
    // Rust 自有：裝置 SSH host key 釘選（pinned / rejected），隧道刪除時一併刪。
    // Pinned and rejected device SSH host keys per tunnel; deleted with the tunnel.
    (
        "telepy_device_host_key",
        r#"CREATE TABLE "telepy_device_host_key" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "tunnel_id" integer NOT NULL,
            "status" varchar(16) NOT NULL,
            "key_type" varchar(64) NOT NULL,
            "fingerprint" varchar(128) NOT NULL,
            "public_key" text NOT NULL,
            "source" varchar(16) NOT NULL,
            "attempts" integer NOT NULL DEFAULT 0,
            "first_seen" datetime NOT NULL,
            "last_seen" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：每條隧道自己的服務金鑰（私鑰以 SECRET_KEY 衍生的金鑰密封），隧道刪除時一併刪。
    // One service key pair per tunnel (private key sealed with the vault); deleted with the tunnel.
    (
        "telepy_tunnel_service_key",
        r#"CREATE TABLE "telepy_tunnel_service_key" (
            "tunnel_id" integer NOT NULL PRIMARY KEY,
            "public_key" text NOT NULL,
            "private_key" text NOT NULL,
            "fingerprint" varchar(128) NOT NULL,
            "created_at" datetime NOT NULL,
            "verified_at" datetime NULL
        )"#,
    ),
    // Rust 自有：隧道金鑰裝到了哪個 OS 帳號、用它登入成功過沒有（共用金鑰只在每條隧道都驗證過後才移除）。
    // Which accounts hold the tunnel's key and whether a login with it succeeded there.
    (
        "telepy_tunnel_key_account",
        r#"CREATE TABLE "telepy_tunnel_key_account" (
            "tunnel_id" integer NOT NULL,
            "username" varchar(150) NOT NULL,
            "installed_at" datetime NULL,
            "verified_at" datetime NULL,
            PRIMARY KEY ("tunnel_id", "username")
        )"#,
    ),
    // Rust 自有：憑證庫（遠端桌面的登入，密碼只存密文），隧道 / 區網主機刪除時一併刪。
    // Credential vault (saved desktop logins, password sealed); deleted with the tunnel or the LAN host.
    (
        "telepy_credential",
        r#"CREATE TABLE "telepy_credential" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "label" varchar(100) NOT NULL,
            "protocol" varchar(8) NOT NULL,
            "tunnel_id" integer NOT NULL,
            "lan_host_id" integer NULL,
            "port" integer NULL,
            "login" varchar(256) NOT NULL,
            "domain" varchar(256) NOT NULL,
            "secret" text NOT NULL,
            "secret_kinds" varchar(32) NOT NULL DEFAULT '',
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL,
            "last_used_at" datetime NULL
        )"#,
    ),
    // Rust 自有：webhook（個人的 = 某個使用者自己的；site = 管理員們共管的全站 webhook）。
    // Webhooks: personal ones belong to one user; site-wide ones are shared by the admins.
    (
        "telepy_webhook",
        r#"CREATE TABLE "telepy_webhook" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NULL,
            "scope" varchar(8) NOT NULL,
            "name" varchar(80) NOT NULL,
            "url" varchar(1024) NOT NULL,
            "format" varchar(16) NOT NULL,
            "language" varchar(8) NOT NULL DEFAULT 'en',
            "events" text NOT NULL,
            "all_tunnels" bool NOT NULL DEFAULT 1,
            "delay" integer NOT NULL DEFAULT 60,
            "secret" text NOT NULL DEFAULT '',
            "enabled" bool NOT NULL DEFAULT 1,
            "paused_reason" varchar(32) NOT NULL DEFAULT '',
            "failures" integer NOT NULL DEFAULT 0,
            "last_status" varchar(8) NOT NULL DEFAULT '',
            "last_at" datetime NULL,
            "last_code" integer NULL,
            "last_error" text NOT NULL DEFAULT '',
            "created_at" datetime NOT NULL,
            "updated_at" datetime NOT NULL,
            "headers" text NOT NULL DEFAULT ''
        )"#,
    ),
    // Rust 自有：webhook 只收這幾條隧道（all_tunnels = 0 時）。/ The tunnels a webhook is limited to.
    (
        "telepy_webhook_tunnel",
        r#"CREATE TABLE "telepy_webhook_tunnel" (
            "webhook_id" integer NOT NULL,
            "tunnel_id" integer NOT NULL,
            PRIMARY KEY ("webhook_id", "tunnel_id")
        )"#,
    ),
    // Rust 自有：webhook 最近的送出紀錄（每個 webhook 留最新 50 筆）。/ Recent deliveries, the latest 50 per webhook.
    (
        "telepy_webhook_delivery",
        r#"CREATE TABLE "telepy_webhook_delivery" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "webhook_id" integer NOT NULL,
            "event" varchar(48) NOT NULL,
            "message_id" varchar(40) NOT NULL,
            "at" datetime NOT NULL,
            "status" varchar(8) NOT NULL,
            "http_status" integer NULL,
            "error" text NOT NULL DEFAULT '',
            "attempts" integer NOT NULL DEFAULT 1,
            "duration_ms" integer NOT NULL DEFAULT 0,
            "test" bool NOT NULL DEFAULT 0,
            "body" text NOT NULL DEFAULT '',
            "event_json" text NOT NULL DEFAULT '',
            "redelivered_from" integer NULL
        )"#,
    ),
    // Rust 自有：隧道的 owner / ADMIN 把自己的隧道退出某個「預設」全站 webhook（強制的不理會）。
    // A tunnel's owner / ADMIN opting that tunnel out of a "default" site-wide webhook (enforced ones ignore it).
    (
        "telepy_webhook_optout",
        r#"CREATE TABLE "telepy_webhook_optout" (
            "webhook_id" integer NOT NULL,
            "user_id" integer NOT NULL,
            "tunnel_id" integer NOT NULL,
            "created_at" datetime NOT NULL,
            PRIMARY KEY ("webhook_id", "user_id", "tunnel_id")
        )"#,
    ),
    // Rust 自有：個人 SSH 金鑰的到期通知送過了沒（每把金鑰、每個階段、每個到期時間一次）。
    // Which personal SSH key expiry notices were sent (once per key, stage and expiry time).
    (
        "telepy_key_expiry_notice",
        r#"CREATE TABLE "telepy_key_expiry_notice" (
            "key_id" integer NOT NULL,
            "stage" varchar(8) NOT NULL,
            "expires_at" datetime NOT NULL,
            "sent_at" datetime NOT NULL,
            PRIMARY KEY ("key_id", "stage")
        )"#,
    ),
    // Rust 自有：使用者群組（誰可以用哪些 Telepy 功能；通道也可以分享給群組，見 `telepy_group_share`）。
    // User groups (who may use which Telepy features; tunnels can be shared with them too, see `telepy_group_share`).
    (
        "telepy_user_group",
        r#"CREATE TABLE "telepy_user_group" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "name" varchar(64) NOT NULL UNIQUE,
            "description" varchar(256) NOT NULL DEFAULT '',
            "created_at" datetime NOT NULL
        )"#,
    ),
    (
        "telepy_user_group_member",
        r#"CREATE TABLE "telepy_user_group_member" (
            "group_id" integer NOT NULL,
            "user_id" integer NOT NULL,
            PRIMARY KEY ("group_id", "user_id")
        )"#,
    ),
    // 一列 = 某個對象（user / group / everyone）對某個功能的允許或拒絕；沒有列 = 沿用上一層。
    // One row = allow or deny of one feature for a subject (user / group / everyone); no row = inherit.
    (
        "telepy_feature_grant",
        r#"CREATE TABLE "telepy_feature_grant" (
            "subject_kind" varchar(8) NOT NULL,
            "subject_id" integer NOT NULL,
            "feature" varchar(32) NOT NULL,
            "allowed" bool NOT NULL,
            "updated_at" datetime NOT NULL,
            PRIMARY KEY ("subject_kind", "subject_id", "feature")
        )"#,
    ),
    // Rust 自有：委派 token（個人 API token / OAuth app）打的每一個 REST 請求與 PAT 的 MCP tool call（不含 query string）。
    // Every REST request made with a delegated token and every MCP tool call made with a personal token (no query strings).
    (
        "telepy_api_call",
        r#"CREATE TABLE "telepy_api_call" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "at" datetime NOT NULL,
            "user_id" integer NOT NULL,
            "token_id" integer NULL,
            "grant_id" integer NULL,
            "client_name" varchar(200) NOT NULL,
            "kind" varchar(8) NOT NULL,
            "method" varchar(10) NOT NULL,
            "route" varchar(300) NOT NULL,
            "tunnel_id" integer NULL,
            "status" integer NOT NULL,
            "duration_ms" integer NOT NULL,
            "ip" varchar(64) NULL,
            "error" varchar(300) NULL
        )"#,
    ),
    // Rust 自有：呼叫紀錄的每小時彙總（明細有列數上限，長期的數量與圖表看這張）。沒有 token / grant = 0，才放得進唯一索引。
    // The call log's hourly roll-up (the detail rows are capped; long-term counts and charts read this). 0 = no token /
    // no grant, so the unique index can cover them.
    (
        "telepy_api_call_hourly",
        r#"CREATE TABLE "telepy_api_call_hourly" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "hour" varchar(13) NOT NULL,
            "user_id" integer NOT NULL,
            "token_id" integer NOT NULL DEFAULT 0,
            "grant_id" integer NOT NULL DEFAULT 0,
            "method" varchar(10) NOT NULL,
            "route" varchar(301) NOT NULL,
            "calls" integer NOT NULL DEFAULT 0,
            "errors" integer NOT NULL DEFAULT 0,
            "duration_ms" integer NOT NULL DEFAULT 0,
            "max_ms" integer NOT NULL DEFAULT 0
        )"#,
    ),
    // Rust 自有：已套用的一次性 data migration。/ One-off data migrations already applied.
    (
        "telepy_data_migration",
        r#"CREATE TABLE "telepy_data_migration" (
            "name" varchar(128) NOT NULL PRIMARY KEY,
            "applied_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：隧道在裝置上的名稱（隨機安裝代號）與最近一次盤點到的東西（JSON），隧道刪除時一併刪。
    // A tunnel's names on its device (a random install id) and what the last survey found there; deleted with the tunnel.
    (
        "telepy_device_install",
        r#"CREATE TABLE "telepy_device_install" (
            "tunnel_id" integer NOT NULL PRIMARY KEY,
            "install_id" varchar(16) NOT NULL,
            "created_at" datetime NOT NULL,
            "survey" text NULL,
            "surveyed_at" datetime NULL,
            "survey_error" text NULL,
            "renamed_at" datetime NULL,
            "renamed_from" text NULL,
            "join_facts" text NULL,
            "join_facts_at" datetime NULL,
            "carrier" text NULL,
            "carrier_checked_at" datetime NULL
        )"#,
    ),
    // Rust 自有：發過、隧道已經刪掉的安裝代號（帳本）。裝置上留下的 `telepy-<代號>` 對得上這裡，就知道是哪條刪掉的
    // 隧道留下的，不必猜名字的形狀；新代號也不會跟它們重複。
    // Install ids of deleted tunnels (the ledger): a `telepy-<id>` left on a device is matched here instead of guessed
    // from its shape, and new ids never repeat them.
    (
        "telepy_device_install_retired",
        r#"CREATE TABLE "telepy_device_install_retired" (
            "install_id" varchar(16) NOT NULL PRIMARY KEY,
            "tunnel_id" integer NOT NULL,
            "tunnel_name" varchar(255) NOT NULL,
            "user_id" integer NOT NULL,
            "retired_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：一行指令加入的票（token 只存 SHA-256；`data` = 票的 JSON）；見 db/join_tickets.rs、join/mod.rs。
    // Join tickets (the token as its SHA-256 only; `data` = the ticket as JSON); see db/join_tickets.rs, join/mod.rs.
    (
        "telepy_join_ticket",
        r#"CREATE TABLE "telepy_join_ticket" (
            "token_hash" varchar(64) NOT NULL PRIMARY KEY,
            "id" varchar(32) NOT NULL,
            "user_id" integer NOT NULL,
            "expires_at" datetime NOT NULL,
            "data" text NOT NULL
        )"#,
    ),
    // Rust 自有：密碼重設連結（只存祕密的 SHA-256；一個帳號同時最多一條有效）；見 db/passwords.rs。
    // Password reset links (only the secret's SHA-256; at most one live per account); see db/passwords.rs.
    (
        "telepy_password_link",
        r#"CREATE TABLE "telepy_password_link" (
            "id" integer NOT NULL PRIMARY KEY AUTOINCREMENT,
            "user_id" integer NOT NULL,
            "token_hash" varchar(64) NOT NULL UNIQUE,
            "created_by" integer NULL,
            "created_at" datetime NOT NULL,
            "expires_at" datetime NOT NULL,
            "used_at" datetime NULL,
            "revoked_at" datetime NULL
        )"#,
    ),
    // Rust 自有：臨時密碼留下的待辦（先換密碼、再重新設定第二因素）；兩項都完成就刪列。
    // What a temporary password leaves to do (choose a password, set a second factor up again); deleted once done.
    (
        "telepy_account_pending",
        r#"CREATE TABLE "telepy_account_pending" (
            "user_id" integer NOT NULL PRIMARY KEY,
            "must_change_password" bool NOT NULL DEFAULT 0,
            "reenroll_factor" bool NOT NULL DEFAULT 0,
            "set_by" integer NULL,
            "set_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：管理員建立、等第一次 Google 登入的帳號（驗證過的 email 完全相同才連）；連上或刪帳號時刪列。
    // Accounts an admin created for Google sign-in: linked on the first Google sign-in with exactly this verified
    // email; the row goes once linked.
    (
        "telepy_google_invite",
        r#"CREATE TABLE "telepy_google_invite" (
            "user_id" integer NOT NULL PRIMARY KEY,
            "email" varchar(254) NOT NULL,
            "created_by" integer NULL,
            "created_at" datetime NOT NULL
        )"#,
    ),
    // Rust 自有：自己註冊、等管理員核准（或被拒絕）的帳號；核准就刪列，被拒絕的帳號留 7 天後跟帳號一起刪。
    // Self-registered accounts waiting for an administrator (or declined): the row goes on approval; a declined
    // account is kept 7 days, then deleted together with it.
    (
        "telepy_registration",
        r#"CREATE TABLE "telepy_registration" (
            "user_id" integer NOT NULL PRIMARY KEY,
            "method" varchar(16) NOT NULL,
            "email" varchar(254) NOT NULL DEFAULT '',
            "note" varchar(300) NOT NULL DEFAULT '',
            "ip" varchar(45) NULL,
            "requested_at" datetime NOT NULL,
            "status" varchar(16) NOT NULL DEFAULT 'pending',
            "decided_by" integer NULL,
            "decided_at" datetime NULL,
            "reason" varchar(300) NOT NULL DEFAULT ''
        )"#,
    ),
];
