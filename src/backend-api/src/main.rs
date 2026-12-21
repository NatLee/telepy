//! `telepy-server`：serve（預設）/ migrate / create-superuser / create-user / reset-password / openapi / doctor / import-user-keys /
//! keygen / geoip / oui。維運指令都在容器裡跑（`docker compose exec backend telepy-server …`），主機不需要任何腳本。
//! 啟動流程 = Django 版 docker-entrypoint 的 migrate + post_migrate signals + 聽埠，一個 binary 搞定，
//! 不需要 supervisor / collectstatic。


#[macro_use]
extern crate telepy_server;
use clap::{Parser, Subcommand};
use tracing_subscriber::{fmt, layer::SubscriberExt, reload, util::SubscriberInitExt, EnvFilter, Layer};

use telepy_server::auth::password::make_password;
use telepy_server::config::Config;
use telepy_server::db::{self, Db};
use telepy_server::state::AppState;

/// 發行版映像的版本（建置時的 `TELEPY_VERSION`，跟 CLI 同一個號碼）；本機建的就是 Cargo.toml 的 0.1.0。
/// The release image's version (`TELEPY_VERSION` at build time, the CLI's number); a local build reports 0.1.0.
const VERSION: &str = match option_env!("TELEPY_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

#[derive(Parser)]
#[command(name = "telepy-server", version = VERSION, about = "Telepy backend (REST + WebSocket)")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the HTTP/WebSocket server (default).
    Serve,
    /// Create or reconcile the database schema and exit.
    Migrate,
    /// Create an administrator account (first user is a superuser anyway).
    CreateSuperuser {
        #[arg(long)]
        username: String,
        #[arg(long, default_value = "")]
        email: String,
        #[arg(long, env = "DJANGO_SUPERUSER_PASSWORD")]
        password: String,
    },
    /// Create the gateway host keys (GATEWAY_HOST_KEYS_DIR) when they are missing.
    /// Existing keys are kept — devices pin them. `serve` does the same at every start.
    Keygen,
    /// Download the offline IP geolocation databases (DB-IP Lite, CC BY 4.0) into GEOIP_DIR, then restart the backend.
    /// Re-run monthly.
    Geoip,
    /// Download IEEE's OUI registry (NIC vendors for LAN hosts) into OUI_DIR, then restart the backend.
    Oui,
    /// Fetch the device carrier (telepy-carrier) for every platform from the release page into CARRIER_DIR, so devices
    /// that cannot reach GitHub get it from this server (otherwise each platform is fetched on its first request).
    FetchCarriers,
    /// Print the OpenAPI document (JSON) to stdout and exit.
    Openapi,
    /// Check the configuration and companion services (read-only); exit 1 when something is broken.
    Doctor {
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Create an account and print its one-time setup link, where the person chooses a password; or, with
    /// --google, an account that is linked on its first Google sign-in with --email. Roles and groups are set in the
    /// web app.
    CreateUser {
        /// The account name.
        username: String,
        /// The person's email; with --google, their Google address.
        #[arg(long)]
        email: Option<String>,
        /// Make it an administrator.
        #[arg(long)]
        admin: bool,
        /// Wait for the first Google sign-in with --email instead of printing a link.
        #[arg(long)]
        google: bool,
        /// How long the link works: 1h to 7d (for example 24h or 3d).
        #[arg(long, default_value = "3d")]
        expires: String,
    },
    /// Give someone a way back in: print a one-time link where they set a new password (their two-step sign-in
    /// stays), or with --temporary set a temporary password (two-step sign-in is removed; at the next sign-in they
    /// choose their own password and set it up again). For when no administrator can sign in to the web app.
    ResetPassword {
        /// The account name.
        username: String,
        /// How long the link works: 1h to 7d (for example 24h or 3d).
        #[arg(long, default_value = "3d")]
        expires: String,
        /// Keep the account's web sign-ins (by default they are signed out).
        #[arg(long)]
        keep_sign_ins: bool,
        /// Set a temporary password instead of printing a link. Read from TELEPY_TEMPORARY_PASSWORD, else from the
        /// first line of stdin.
        #[arg(long)]
        temporary: bool,
    },
    /// Add personal SSH public keys to existing accounts from a JSON file
    /// (`[{"username", "name", "key", "expires_at"?, "description"?}]`), with the same checks as the API.
    /// Exit 1 when any entry was skipped.
    ImportUserKeys {
        /// Path of the JSON file.
        file: std::path::PathBuf,
        /// Check every entry and print the plan without writing anything.
        #[arg(long)]
        dry_run: bool,
    },
}

fn init_logging(config: &Config) -> Vec<tracing_appender::non_blocking::WorkerGuard> {
    // 啟動時還沒讀資料庫，先用環境變數（或預設）；網站設定的 log 等級在 serve 讀完設定後經 reload handle 套上，
    // 存檔時也一樣（`server_settings::apply_log_level`）。
    // The database isn't read yet: start from the variable (or the default); the site setting's level is applied
    // through the reload handles once serve has read the settings, and again on every save.
    let directive = telepy_server::server_settings::log_directive(&config.log_level_effective());
    let filter = move || EnvFilter::try_new(&directive).unwrap_or_else(|_| EnvFilter::new("info"));
    let mut guards = Vec::new();
    let (stdout_filter, stdout_handle) = reload::Layer::new(filter());
    let stdout = fmt::layer().with_target(true).with_filter(stdout_filter);
    let registry = tracing_subscriber::registry().with(stdout);
    if std::fs::create_dir_all(&config.log_root).is_ok() {
        let (all, g1) = tracing_appender::non_blocking(tracing_appender::rolling::daily(&config.log_root, "telepy.log"));
        let (err, g2) = tracing_appender::non_blocking(tracing_appender::rolling::daily(&config.log_root, "error.log"));
        guards.push(g1);
        guards.push(g2);
        let (file_filter, file_handle) = reload::Layer::new(filter());
        registry
            .with(fmt::layer().with_ansi(false).with_writer(all).with_filter(file_filter))
            .with(fmt::layer().with_ansi(false).with_writer(err).with_filter(EnvFilter::new("warn")))
            .init();
        telepy_server::server_settings::set_log_reloader(move |d| {
            let f = || EnvFilter::try_new(d).map_err(|e| e.to_string());
            stdout_handle.reload(f()?).map_err(|e| e.to_string())?;
            file_handle.reload(f()?).map_err(|e| e.to_string())
        });
    } else {
        registry.init();
        telepy_server::server_settings::set_log_reloader(move |d| stdout_handle.reload(EnvFilter::try_new(d).map_err(|e| e.to_string())?).map_err(|e| e.to_string()));
    }
    guards
}

async fn open_db(config: &Config) -> anyhow::Result<Db> {
    let db = Db::open(&config.db_path).await?;
    db::schema::ensure_schema(&db.write).await?;
    Ok(db)
}

/// 沒設 `SECRET_KEY` 就在 DATA_DIR 產生一把（只有第一次），開 DB 後把舊金鑰加密的資料改用它重新加密。
/// Without `SECRET_KEY`, generate one in DATA_DIR (the first time only); after the database opens, re-seal what the
/// old key sealed.
fn ensure_secret_key(config: &mut Config) -> anyhow::Result<()> {
    if config.ensure_secret_key().map_err(|e| anyhow::anyhow!("cannot write {}: {e}", telepy_server::secret_key::path(&config.data_dir).display()))? {
        tracing::warn!(
            file = %telepy_server::secret_key::path(&config.data_dir).display(),
            "SECRET_KEY was not set: generated a random one and saved it beside the database. Back it up with db.sqlite3. Everyone signs in again once."
        );
    }
    Ok(())
}

async fn reseal(config: &Config, db: &db::Db) {
    let vault = telepy_server::vault::Vault::new(&config.secret_key);
    let totp = telepy_server::mfa::SecretBox::new(&config.secret_key);
    match telepy_server::secret_key::reseal_all(db, &vault, &totp).await {
        Ok(0) => {}
        Ok(n) => tracing::info!(values = n, "re-encrypted saved secrets that still used the old public default key"),
        Err(e) => tracing::warn!(error = %e, "cannot re-encrypt saved secrets (they still open; retried at the next start)"),
    }
}

async fn serve(mut config: Config) -> anyhow::Result<()> {
    ensure_secret_key(&mut config)?;
    tracing::info!(db = ?config.db_path, bind = %config.bind, debug = config.debug, "starting telepy-server");
    // 缺的 gateway 主機金鑰在這裡補；已有的不動。/ Missing keys are created here; existing ones are kept.
    for o in telepy_server::keygen::ensure(&config) {
        match &o {
            telepy_server::keygen::Outcome::Kept(_) => {}
            telepy_server::keygen::Outcome::Failed(..) => tracing::warn!("{}", telepy_server::keygen::line(&o)),
            _ => tracing::info!("{}", telepy_server::keygen::line(&o)),
        }
    }
    let db = open_db(&config).await?;
    reseal(&config, &db).await;
    // 網站設定裡的伺服器設定（環境變數有設的照樣優先）；log 等級在這裡換成生效的那個。
    // The saved server settings (set variables still win); the log level switches to the one in effect here.
    config.reload_saved(&db).await?;
    let state = AppState::new(config.clone(), db)?;
    // 一行指令加入的票：上次執行還沒用完的載回來（重開機不讓貼到一半的指令失效），之後的改動照順序寫進資料庫。
    // Join tickets: load the previous run's live ones (a restart doesn't void a command being pasted), then write
    // every change to the database in order.
    match state.join.attach(state.db.clone()).await {
        Ok(0) => {}
        Ok(n) => tracing::info!(tickets = n, "join commands from the previous run are still valid"),
        Err(e) => tracing::warn!(error = %e, "join commands are kept in memory only this run"),
    }
    tokio::spawn(telepy_server::monitor::runner::run(state.clone(), std::time::Duration::from_secs(5)));
    state.remote_browser.cleanup_orphans(&state.db).await;
    // 限時分享：到期的每 30 秒收掉。/ Timed shares end within 30 s of their expiry.
    tokio::spawn(telepy_server::api::sharing::run_expiry(state.clone()));
    // 網頁終端機 shell 失去存取（暫時授權到期、站台關掉斷線保留…）就結束，每 10 秒。/ Shells that lost access end.
    tokio::spawn(telepy_server::access_recheck::run(state.clone()));
    // 上次沒關到的連線紀錄（後端重啟 = 所有 forward 都斷了）。/ Connection rows left open by the last run.
    match telepy_server::db::tunnel_sessions::close_orphans(&state.db).await {
        Ok(0) => {}
        Ok(n) => tracing::info!(rows = n, "closed connection history rows left open by the previous run"),
        Err(e) => tracing::warn!(error = %e, "cannot close orphaned connection history rows"),
    }
    match telepy_server::db::webhooks::fail_unfinished(&state.db).await {
        Ok(0) => {}
        Ok(n) => tracing::info!(rows = n, "webhook deliveries the previous run didn't finish are now marked failed"),
        Err(e) => tracing::warn!(error = %e, "cannot close unfinished webhook deliveries"),
    }
    if config.gateway_enabled {
        match tokio::net::TcpListener::bind(&config.gateway_bind).await {
            Ok(listener) => match telepy_server::gateway::start(state.gateway.clone(), listener) {
                Ok(_task) => {
                    tokio::spawn(state.gateway.clone().run_probes(config.gateway_probe_interval));
                }
                Err(e) => tracing::error!(error = %e, "SSH gateway disabled"),
            },
            Err(e) => tracing::error!(bind = %config.gateway_bind, error = %e, "SSH gateway cannot bind"),
        }
    }
    tokio::spawn(telepy_server::oauth::run_cleanup(state.db.clone()));
    tokio::spawn(telepy_server::db::retention::run(state.db.clone()));
    // 裝置自己的位址（hostname / 內網 / 公網 IP），每次連上問一次；開關每一輪讀。
    // Ask each device for its addresses once per connection; the switch is read every round.
    if config.gateway_enabled {
        tokio::spawn(telepy_server::device_info::run(state.clone()));
    }
    // 終端機錄影：收重啟前沒收尾的、每小時清過期的。/ Terminal recordings: close leftovers, purge hourly.
    tokio::spawn(telepy_server::recording::run(state.clone()));
    // 指令規則：逾時的核准申請。/ Command rules: expire approval requests nobody answered.
    tokio::spawn(telepy_server::command_rules::run(state.clone()));
    // 個人 SSH 金鑰快到期 / 已到期的 webhook 事件。/ Webhook events for personal SSH keys about to expire or expired.
    tokio::spawn(telepy_server::webhooks::keys::run(state.clone()));
    tokio::spawn(telepy_server::webhooks::tokens::run(state.clone()));
    tokio::spawn(telepy_server::db::audit_chain::run(state.db.clone()));
    tokio::spawn(telepy_server::ai::run_reaper(state.clone(), telepy_server::ai::REAP_INTERVAL));
    tokio::spawn(telepy_server::proxy::run(state.clone()));
    tokio::spawn(telepy_server::proxy::listener::run(state.clone()));
    tokio::spawn(state.pool.clone().run_reaper());
    tokio::spawn(state.desktop.clone().run_reaper(state.db.clone()));
    tokio::spawn(state.rustdesk.clone().run_reaper(state.db.clone()));
    tokio::spawn(telepy_server::device_keys::run(state.clone()));
    // 沒傳完的上傳留在裝置上的暫存檔（閒置 24 小時就清）。/ Part files of uploads left unfinished on devices.
    tokio::spawn(telepy_server::uploads::run(state.clone()));
    // 區網定時重掃。/ Scheduled LAN rescans.
    tokio::spawn(telepy_server::lan::schedule::run(state.clone()));
    // 區網主機的檔案 session：閒置 / 權限沒了就關。/ LAN file sessions: closed when idle or access is gone.
    tokio::spawn(telepy_server::lan::files::run(state.clone()));
    // 裝置載體每天檢查一次新版（網站設定可以關）。/ Device carriers: a daily check for a newer release (a site setting).
    tokio::spawn(telepy_server::carriers::run(state.clone()));
    // GeoIP 與廠商表：檔案換了就重讀，每月自動更新（網站設定可以關）。/ GeoIP and vendor data: reload changed files, refresh monthly.
    tokio::spawn(telepy_server::datasets::run(state.clone()));
    if config.remote_browser_gc {
        tokio::spawn(state.remote_browser.clone().run_reaper(state.db.clone()));
    }
    let app = telepy_server::app::build(state.clone());
    let listener = tokio::net::TcpListener::bind(&config.bind).await?;
    tracing::info!(addr = %config.bind, "listening");
    // ConnectInfo：沒有 X-Forwarded-For 時（直接連後端）用 socket 對端當來源 IP。/ Peer address for `ClientMeta`.
    // 收到關機訊號就停掉裝置握手（不再開新的、取消跑著的）：卡住的取用不會把 HTTP 收尾拖到 30 秒。
    // On the shutdown signal, stop device handshakes at once (no new ones, running ones cancelled), so a stalled
    // acquisition does not hold the HTTP drain for 30 s.
    let pool = state.pool.clone();
    let signalled = async move {
        shutdown_signal().await;
        pool.stop();
    };
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).with_graceful_shutdown(signalled).await?;
    // 握手的 task 有上限地收尾。/ Handshake tasks drained within a bound.
    state.pool.shut_down(telepy_server::ssh::pool::SHUTDOWN_DRAIN).await;
    // 關機前把還沒寫完的加入指令寫進資料庫（部署重啟不會讓撤銷或用掉的指令復活）。/ Before exiting, write the join
    // commands still queued (a deploy's restart can't revive a revoked or used command).
    state.join.flushed().await;
    // 開著的連線期間在這裡收掉、寫進資料庫：重啟後的連線歷史不會把這段算成從最後一次看到就斷了（#764）。/ Open connection
    // periods are closed and written here, so after the restart the history does not count them as ending when last seen
    // (#764).
    if !state.gateway.close_periods(std::time::Duration::from_secs(5)).await {
        tracing::warn!("connection records were not all written before exit");
    }
    Ok(())
}

async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    // SIGTERM 裝不上（極少見）：只剩 Ctrl+C 能優雅關機，伺服器照常服務。/ Without a SIGTERM handler (rare) only Ctrl+C shuts down gracefully; the server still serves.
    let mut term = signal(SignalKind::terminate()).map_err(|e| tracing::warn!(error = %e, "cannot listen for SIGTERM")).ok();
    let terminated = async {
        match term.as_mut() {
            Some(t) => {
                t.recv().await;
            }
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {},
        _ = terminated => {},
    }
    tracing::info!("shutdown signal received");
}

/// 維運指令的結尾：失敗 = 結束碼 1。/ How a maintenance command ends: a failure exits with 1.
fn finish(ok: bool) -> anyhow::Result<()> {
    if !ok {
        exit(1);
    }
    Ok(())
}

/// 以 `code` 結束；報告寫不出去（導到 `/dev/full`、磁碟滿）時不說成功，改成 1 並說原因。
/// Exit with `code`; when the report could not be written (sent to `/dev/full`, a full disk) success becomes 1, with
/// the reason.
fn exit(code: i32) -> ! {
    match telepy_server::out::finish() {
        Some(why) if code == 0 => {
            eoutln!("telepy-server: could not write the output: {why}");
            std::process::exit(1);
        }
        _ => std::process::exit(code),
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let result = run(Cli::parse()).await;
    if result.is_ok() && telepy_server::out::finish().is_some() {
        exit(0);
    }
    result
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    match cli.command.unwrap_or(Command::Serve) {
        Command::Openapi => {
            // 不碰 DB、不開 log（stdout 要保持乾淨給 pipe 用）。/ No DB, no logging: keep stdout clean for pipes.
            outln!("{}", telepy_server::app::openapi().to_pretty_json()?);
            Ok(())
        }
        Command::Doctor { json } => {
            // 也不開 log：報告本身就是輸出。/ No logging either: the report is the output.
            let config = Config::from_env();
            let checks = telepy_server::doctor::run(&config).await;
            if json {
                outln!("{}", serde_json::to_string_pretty(&checks)?);
            } else {
                out!("{}", telepy_server::doctor::render(&checks));
            }
            if telepy_server::doctor::failed(&checks) {
                exit(1);
            }
            Ok(())
        }
        // 維運指令：輸出就是報告，不開 log。/ Maintenance commands: the report is the output, no logging.
        Command::Keygen => {
            let config = Config::from_env();
            let ok = {
                let out = telepy_server::keygen::ensure(&config);
                out!("{}", telepy_server::keygen::render(&out));
                if out.iter().any(|o| matches!(o, telepy_server::keygen::Outcome::Created(..))) {
                    outln!("Restart the backend to use the new keys: docker compose restart backend");
                }
                !telepy_server::keygen::failed(&out)
            };
            finish(ok)
        }
        Command::Geoip => {
            let config = Config::from_env();
            let ok = {
                outln!("Downloading DB-IP Lite into {} ...", config.geoip_dir.display());
                match telepy_server::datasets::fetch_geoip(&config.geoip_dir, chrono::Utc::now().date_naive()).await {
                    Ok(lines) => {
                        for l in lines {
                            outln!("  {l}");
                        }
                        outln!("Done. The running backend loads them within an hour; to load them now: docker compose restart backend");
                        outln!("{}", telepy_server::datasets::ATTRIBUTION);
                        true
                    }
                    Err(e) => {
                        eoutln!("download failed:\n{e:#}");
                        false
                    }
                }
            };
            finish(ok)
        }
        Command::FetchCarriers => {
            let config = Config::from_env();
            let ok = {
                let carriers = telepy_server::carriers::Carriers::new(&config, reqwest::Client::builder().user_agent("telepy-server").build()?)?;
                outln!("Fetching the device carriers from {} into {} ...", carriers.releases(), carriers.dir().display());
                let run = carriers.prefetch().await;
                if let Some(e) = &run.error {
                    outln!("  FAILED: {e}");
                }
                for u in &run.updated {
                    let c = carriers.cached(&u.target);
                    let was = match (u.was, &u.from) {
                        ("release", Some(v)) => format!(", was {v}"),
                        ("manual", _) => ", replaced a hand-placed one".to_string(),
                        _ => String::new(),
                    };
                    outln!("  {}: {} {} bytes{was}", u.target, run.tag.as_deref().unwrap_or(""), c.map(|c| c.size).unwrap_or(0));
                }
                for t in &run.current {
                    outln!("  {t}: already {}", run.tag.as_deref().unwrap_or(""));
                }
                for (t, e) in &run.failed {
                    outln!("  {t}: FAILED: {e}");
                }
                run.ok()
            };
            finish(ok)
        }
        Command::Oui => {
            let config = Config::from_env();
            let ok = {
                outln!("Downloading the IEEE OUI registry into {} ...", config.oui_dir.display());
                match telepy_server::datasets::fetch_oui(&config.oui_dir).await {
                    Ok(line) => {
                        outln!("  {line}");
                        outln!("Done. The running backend loads it within an hour; to load it now: docker compose restart backend");
                        true
                    }
                    Err(e) => {
                        eoutln!("download failed: {e:#}");
                        false
                    }
                }
            };
            finish(ok)
        }
        Command::CreateUser { username, email, admin, google, expires } => {
            let config = Config::from_env();
            let db = open_db(&config).await?;
            let state = AppState::new(config, db)?;
            let code = telepy_server::api::passwords::create_command(&state, &username, email.as_deref(), admin, google, &expires).await?;
            exit(code);
        }
        Command::ResetPassword { username, expires, keep_sign_ins, temporary } => {
            let config = Config::from_env();
            let db = open_db(&config).await?;
            let state = AppState::new(config, db)?;
            let code = telepy_server::api::passwords::reset_command(&state, &username, &expires, !keep_sign_ins, temporary).await?;
            exit(code);
        }
        Command::ImportUserKeys { file, dry_run } => {
            // 不開 log：stdout 只放報告（gateway 事件照樣寫進 DB 與 ssh-gateway.log）。
            // No logging: stdout carries only the report (the gateway events still reach the DB and ssh-gateway.log).
            let config = Config::from_env();
            let text = std::fs::read_to_string(&file).map_err(|e| anyhow::anyhow!("cannot read {}: {e}", file.display()))?;
            let items = telepy_server::import_keys::parse_items(&text).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?;
            let db = open_db(&config).await?;
            let state = AppState::new(config, db)?;
            let lines = telepy_server::import_keys::run(&state, &items, dry_run).await?;
            out!("{}", telepy_server::import_keys::render(&lines, dry_run));
            if telepy_server::import_keys::failed(&lines) {
                exit(1);
            }
            Ok(())
        }
        Command::Serve => {
            let config = Config::from_env();
            let _guards = init_logging(&config);
            serve(config).await
        }
        Command::Migrate => {
            let mut config = Config::from_env();
            let _guards = init_logging(&config);
            ensure_secret_key(&mut config)?;
            let db = open_db(&config).await?;
            reseal(&config, &db).await;
            outln!("schema is up to date: {}", config.db_path.display());
            Ok(())
        }
        Command::CreateSuperuser { username, email, password } => {
            let config = Config::from_env();
            let _guards = init_logging(&config);
            let db = open_db(&config).await?;
            let hash = make_password(&password);
            let user = db::users::create(
                &db,
                db::users::NewUser { username: &username, password_hash: &hash, email: &email, first_name: "", last_name: "" },
            )
            .await?;
            db::users::set_flags(&db, user.id, Some(true), Some(true)).await?;
            outln!("superuser '{}' created (id={})", user.username, user.id);
            Ok(())
        }
    }
}
