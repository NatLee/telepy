//! `telepy-server doctor`：在後端容器裡檢查設定與相依服務（`docker compose exec backend telepy-server doctor`），列出
//! ✓ / ! / ✗，有 ✗ 時以非零結束。只讀：不改 schema、不寫任何資料（審計鏈驗證用讀取 transaction）。管理區的「伺服器健康」
//! 頁跑的是同一組檢查。
//! Read-only health check of the backend's configuration and dependencies; the admin section's Server health page runs
//! the same checks.

use crate::util::TimeMath;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::config::Config;
use crate::db::{self, Db};

/// `.env.example` 以前給的範例值（kasm-browser 的 `session_manager.py` `EXAMPLE_TOKEN` 是同一個字串）。
/// The example value `.env.example` used to carry (the same string as the session manager's `EXAMPLE_TOKEN`).
pub const EXAMPLE_INTERNAL_API_TOKEN: &str = "your-random-secret-string";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    /// 選用的功能沒開，或只是提示。/ Optional feature off, or a note.
    Info,
    /// 能跑，但某些功能不能用或不安全。/ Runs, but something is unavailable or unsafe.
    Warn,
    /// 核心功能壞了。/ A core function is broken.
    Fail,
}

impl Status {
    fn symbol(self) -> &'static str {
        match self {
            Status::Ok => "✓",
            Status::Info => "i",
            Status::Warn => "!",
            Status::Fail => "✗",
        }
    }
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Info => "info",
            Status::Warn => "warn",
            Status::Fail => "fail",
        }
    }

    /// 只有 ⚠ / ✗ 能被確認。/ Only warnings and failures can be acknowledged.
    pub fn is_problem(self) -> bool {
        matches!(self, Status::Warn | Status::Fail)
    }
}

/// 管理員對一個結果的確認（顯示用）。/ An admin's acknowledgement of a result, as shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ack {
    pub by: String,
    /// RFC 3339 `…Z`
    pub at: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    /// 穩定的機器 id，前端用來分組與翻譯。/ Stable machine id the frontend groups and translates by.
    pub id: &'static str,
    pub name: &'static str,
    pub status: Status,
    pub detail: String,
    /// 結果的指紋：問題一變就變，沒變就一樣（確認只對同一個指紋有效）。
    /// Changes whenever the problem changes and stays put while it doesn't (an acknowledgement holds for one fingerprint).
    pub fingerprint: String,
    /// 對現在這個結果的確認。/ An acknowledgement of this exact result.
    pub ack: Option<Ack>,
    /// 之前的確認，但結果已經變了。/ An earlier acknowledgement of a result that has changed since.
    pub stale_ack: Option<Ack>,
    /// 結果是什麼時候得到的（RFC 3339 `…Z`），只有沿用之前結果的檢查有（審計鏈）；其他都是這次跑的。
    /// When the result was obtained (RFC 3339 `…Z`), only on checks that may reuse an earlier result (the audit
    /// chain); every other check ran just now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
}

fn check(id: &'static str, name: &'static str, status: Status, detail: impl Into<String>) -> Check {
    let detail = detail.into();
    let fingerprint = fingerprint(&[id, status.as_str(), &detail]);
    Check { id, name, status, detail, fingerprint, ack: None, stale_ack: None, checked_at: None }
}

impl Check {
    /// 換掉預設指紋（detail 裡有會一直變的數字時）；一定帶上 id 與狀態。
    /// Replace the default fingerprint (when the detail holds numbers that keep changing); id and status always count.
    fn fp(mut self, parts: &[&str]) -> Self {
        let mut all = vec![self.id, self.status.as_str()];
        all.extend_from_slice(parts);
        self.fingerprint = fingerprint(&all);
        self
    }
}

/// 純函式：SHA-256(長度前綴的各部分) 的前 16 個 hex 字元。/ First 16 hex characters of SHA-256 over length-prefixed parts.
pub fn fingerprint(parts: &[&str]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_be_bytes());
        h.update(p.as_bytes());
    }
    h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// 存著的一筆確認（`telepy_health_ack`）。/ A stored acknowledgement.
pub use crate::db::health_acks::AckRow;

/// 純函式：把存著的確認對到檢查上；回傳「已經沒問題」的檢查 id（它們的確認該刪）。
/// 指紋相同且仍是 ⚠ / ✗ = `ack`；指紋不同 = `stale_ack`；變成 ✓ / i = 不顯示、回傳要刪。
/// Match stored acknowledgements to checks. Same fingerprint and still a problem = `ack`; a different fingerprint
/// = `stale_ack`; now ok / info = neither, and the id is returned so the caller can delete it.
pub fn apply_acks(checks: &mut [Check], stored: &[AckRow]) -> Vec<String> {
    let mut resolved = Vec::new();
    for c in checks.iter_mut() {
        c.ack = None;
        c.stale_ack = None;
        let Some(a) = stored.iter().find(|a| a.check_id == c.id) else { continue };
        if !c.status.is_problem() {
            resolved.push(a.check_id.clone());
            continue;
        }
        let shown = Ack { by: a.username.clone(), at: a.at.clone(), note: a.note.clone() };
        if a.fingerprint == c.fingerprint {
            c.ack = Some(shown);
        } else {
            c.stale_ack = Some(shown);
        }
    }
    resolved
}

/// 核心表（缺了代表 schema 沒補齊）。/ Tables whose absence means the schema was never reconciled.
const KEY_TABLES: &[&str] = &["auth_user", "site_settings_sitesettings", "telepy_gateway_event", "telepy_device_host_key", "telepy_audit_anchor", "telepy_lan_host"];

fn writable(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let probe = dir.join(format!(".doctor-{}", std::process::id()));
    std::fs::write(&probe, b"ok").map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

async fn tcp_reachable(addr: &str, timeout: Duration) -> Result<(), String> {
    match tokio::time::timeout(timeout, tokio::net::TcpStream::connect(addr)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("timed out".into()),
    }
}

/// 跑全部檢查（CLI 用：自己開資料庫，沒有檔案就不開，免得建出一個空的）。
/// Run every check, opening the database itself (the CLI; a missing file is not created).
pub async fn run(config: &Config) -> Vec<Check> {
    let db = if !config.db_path.exists() {
        Err(format!("{} does not exist; start the backend once (it creates and reconciles the schema)", config.db_path.display()))
    } else {
        Db::open(&config.db_path).await.map_err(|e| format!("cannot open {}: {e}", config.db_path.display()))
    };
    // 自己開的資料庫才設錨點檔；run_with 不動呼叫端的 Db。/ Only a Db we opened gets the anchors file; run_with leaves the caller's Db alone.
    if let Ok(db) = &db {
        db.audit.set_anchors_file(config.log_root.join(db::audit_chain::ANCHORS_FILE));
    }
    run_with(config, db, AuditLog::Now).await
}

/// 審計鏈那一項看哪一次驗證。/ Which verification the audit-log check goes by.
pub enum AuditLog {
    /// 現在驗一次（CLI、按重新整理）。/ One made now (the CLI, Refresh).
    Now,
    /// 最近一次，超過這麼久才現在驗（伺服器狀態頁打開時；背景每 10 分鐘驗一次）。/ The latest, or one made now when it is older than this (the Server health page on open; the background verifies every 10 minutes).
    Within(Duration),
    /// 呼叫的人剛驗完的（重新封存之後）。/ The one the caller has just made (after a re-seal).
    Just(Box<Check>),
}

/// 跑全部檢查，資料庫由呼叫端給（管理區的「伺服器狀態」頁用後端自己開著的那個）；`Err` = 開不了的原因。
/// 彼此無關的檢查同時跑（審計鏈、DNS、guacd / kasm、GeoIP / OUI 讀檔），總時間 ≈ 最慢的那一項，結果照固定順序排。
/// Run every check on a database the caller opened (the admin "Server health" page passes the backend's own);
/// `Err` = why it could not be opened. Independent checks run at the same time (the audit chain, DNS, guacd /
/// kasm, reading GeoIP / OUI), so the whole run takes about as long as the slowest one; the order stays fixed.
pub async fn run_with(config: &Config, db: Result<Db, String>, audit: AuditLog) -> Vec<Check> {
    // 網站設定裡的伺服器設定（環境變數有設的照樣優先），報告的是生效的值。/ Report the values in effect.
    if let Ok(db) = &db {
        let _ = config.live.load(db).await;
    }
    let mut out = setting_checks(config);
    let opened = db.as_ref().ok();
    let (database, keys, ssh_host, services, data, addresses, audit) = tokio::join!(
        database_checks(config, db.as_ref()),
        key_checks(config, opened),
        ssh_host_now(config),
        service_checks(config),
        dataset_checks(config),
        client_address_check(config, opened),
        async {
            let db = opened?;
            Some(match audit {
                AuditLog::Now => audit_log_check(db, |_, _| {}).await.0,
                AuditLog::Within(age) => audit_log_checked(db::audit_chain::verify_recent(db, age).await).0,
                AuditLog::Just(check) => *check,
            })
        },
    );
    out.extend(database);
    out.extend(keys);
    out.push(push_check(config));
    out.push(ssh_host);
    out.extend(services);
    out.extend(data);
    out.extend(addresses);
    out.extend(audit);
    // 確認（只讀；表不在的舊資料庫 = 沒有）。/ Acknowledgements (read only; an older database without the table = none).
    if let Some(db) = opened {
        let stored = db::health_acks::list(db).await.unwrap_or_default();
        apply_acks(&mut out, &stored);
    }
    out
}

/// 設定與目錄（不用等任何東西）。/ Settings and directories (nothing to wait for).
fn setting_checks(config: &Config) -> Vec<Check> {
    let mut out = Vec::new();
    out.push(match config.secret_key_source {
        _ if config.secret_key_is_default => check("secret_key", "SECRET_KEY", Status::Warn, "not set yet: the next start of the backend generates one into the data directory. Until then the public legacy default would sign tokens."),
        crate::secret_key::Source::Env => check("secret_key", "SECRET_KEY", Status::Ok, "set in the environment"),
        _ => check("secret_key", "SECRET_KEY", Status::Ok, format!("generated by Telepy in {}: back it up with the database", crate::secret_key::path(&config.data_dir).display())),
    });
    out.push(match config.public_base() {
        Some(u) => check("public_url", "PUBLIC_URL", Status::Ok, format!("{u} ({})", source_label(config, "server_public_url"))),
        None => check("public_url", "PUBLIC_URL", Status::Info, "not set: links and the OAuth issuer come from the request's X-Forwarded-* headers"),
    });
    out.push(if config.internal_api_token.is_empty() {
        check("internal_api_token", "INTERNAL_API_TOKEN", Status::Warn, "empty: the remote browser's session manager accepts calls without a token")
    } else if config.internal_api_token == EXAMPLE_INTERNAL_API_TOKEN {
        // 舊的 .env.example 裡的值：照抄的部署等於用公開的 token。/ The value older .env.example files carried: a public token.
        check("internal_api_token", "INTERNAL_API_TOKEN", Status::Warn, "still the example value from .env.example, which is public: set a long random one")
    } else {
        check("internal_api_token", "INTERNAL_API_TOKEN", Status::Ok, "set")
    });

    for (id, name, dir) in [("data_dir", "data directory", &config.data_dir), ("log_dir", "log directory", &config.log_root)] {
        out.push(match writable(dir) {
            Ok(()) => check(id, name, Status::Ok, format!("{} is writable", dir.display())),
            Err(e) => check(id, name, Status::Fail, format!("{} is not writable: {e}", dir.display())),
        });
    }
    out
}

/// 資料庫：核心表都在才算好。/ Database: every key table must exist.
async fn database_checks(config: &Config, db: Result<&Db, &String>) -> Vec<Check> {
    let db = match db {
        Ok(db) => db,
        Err(why) => return vec![check("database", "database", Status::Fail, why.clone())],
    };
    let mut out = Vec::new();
    let mut missing = Vec::new();
    for t in KEY_TABLES {
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?").bind(t).fetch_one(&db.read).await.unwrap_or(0);
        if n == 0 {
            missing.push(*t);
        }
    }
    if missing.is_empty() {
        let users: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM auth_user WHERE {}", crate::db::users::PEOPLE)).fetch_one(&db.read).await.unwrap_or(0);
        let tunnels: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM authorized_keys_reverseserverauthorizedkeys").fetch_one(&db.read).await.unwrap_or(0);
        match rows_kept_waiting(db.audit.waiting()) {
            // 指紋是這一次等待從什麼時候開始：確認過的是這一次，下一次是另一回事。/ The fingerprint is when this wait began: what was acknowledged is this one, and the next is another matter.
            Some((busy, since)) => out.push(check("database", "database", Status::Warn, format!("{}: {busy}", config.db_path.display())).fp(&["busy", &since.to_string()])),
            None => out.push(check("database", "database", Status::Ok, format!("{} ({users} users, {tunnels} tunnels)", config.db_path.display())).fp(&[])),
        }
        if users == 0 {
            out.push(check("accounts", "accounts", Status::Info, "no account yet: the first sign-up becomes the administrator (or run telepy-server create-superuser in the backend container)"));
        }
    } else {
        let list = missing.join(", ");
        out.push(check("database", "database", Status::Warn, format!("tables missing: {list}. Restart the backend or run telepy-server migrate")).fp(&[&list]));
    }
    out
}

/// 稽核日誌的新行等資料庫等了一分鐘以上：那一行等多久都不放棄（`audit_chain::writing`），所以要有人看得到它在等，不然只有後端自己的 log
/// 裡一句警告。`None` = 沒有在等，或才剛開始等。
/// New lines of the audit log have waited a minute or more for the database: a line never gives up (`audit_chain::writing`), so
/// somebody has to be able to see it waiting, where there was one warning in the backend's own log. `None` = none waits, or only just.
fn rows_kept_waiting(waiting: Option<db::audit_chain::KeptWaiting>) -> Option<(String, i64)> {
    let kept = waiting.filter(|kept| kept.long >= Duration::from_secs(60))?;
    let minutes = crate::util::human_duration(i64::try_from((kept.long.as_secs() / 60).saturating_mul(60)).unwrap_or(i64::MAX));
    let lines = if kept.rows == 1 { "1 new line of the audit log waits to be written, and has for".to_string() } else { format!("{} new lines of the audit log wait to be written, the first of them for", kept.rows) };
    let said = format!(
        "busy. {lines} {minutes}: something else holds the database (a telepy-server command that is still running beside the server, or a copy of the file being made). They are written once it is free, and are lost if the backend stops first."
    );
    Some((said, kept.since))
}

/// 每條隧道的服務金鑰、共用的服務金鑰、gateway 主機金鑰。/ Per-tunnel service keys, the shared service key, gateway host keys.
async fn key_checks(config: &Config, db: Option<&Db>) -> Vec<Check> {
    let mut out = Vec::new();
    // 每條隧道自己的服務金鑰：都解得開才對（SECRET_KEY 換過會解不開，後端退回共用金鑰）。
    // Per-tunnel service keys must all decrypt (a changed SECRET_KEY breaks them, and the backend logs in with nothing else).
    if let Some(db) = db {
        let vault = crate::vault::Vault::new(&config.secret_key);
        match db::tunnel_keys::all_public_keys(db).await {
            Ok(keys) if keys.is_empty() => out.push(check("tunnel_keys", "tunnel keys", Status::Ok, "no tunnel has its own service key yet (created on first use)")),
            Ok(keys) => {
                let mut broken: i32 = 0;
                for (id, _) in &keys {
                    let ok = db::tunnel_keys::get(db, *id).await.ok().flatten().is_some_and(|r| vault.open(&crate::ssh::tunnel_keys::aad(*id), &r.private_key).is_some());
                    if !ok {
                        broken = broken.saturating_add(1);
                    }
                }
                out.push(if broken == 0 {
                    check("tunnel_keys", "tunnel keys", Status::Ok, format!("{} tunnel service keys, all readable", keys.len()))
                } else {
                    check("tunnel_keys", "tunnel keys", Status::Fail, format!("{broken} of {} tunnel service keys cannot be decrypted (SECRET_KEY changed?); Telepy cannot log in to those devices until the previous SECRET_KEY is back", keys.len()))
                        .fp(&[&broken.to_string()])
                });
            }
            Err(e) => out.push(check("tunnel_keys", "tunnel keys", Status::Fail, format!("cannot read tunnel service keys: {e}"))),
        }
    }

    // gateway host keys。/ Gateway host keys.
    out.push(match &config.gateway_host_keys_dir {
        None => check("gateway", "SSH gateway", Status::Warn, "disabled: GATEWAY_HOST_KEYS_DIR is not set, so devices cannot connect"),
        Some(dir) => {
            let keys = crate::gateway::load_host_keys(dir);
            if keys.is_empty() {
                check("gateway", "SSH gateway", Status::Fail, format!("no host key could be loaded from {}. Restart the backend (missing host keys are created at start, the folder must be writable) or run telepy-server keygen", dir.display()))
            } else {
                let algs: Vec<String> = keys.iter().map(|k| k.algorithm().as_str().to_string()).collect();
                check("gateway", "SSH gateway", Status::Ok, format!("{} host key(s): {}", keys.len(), algs.join(", ")))
            }
        }
    });
    out
}

/// 裝置與筆電的 SSH 連哪個名稱：落在 Cloudflare 的代理上就連不到 gateway 的 port。
/// The name devices' and laptops' SSH dial: on Cloudflare's proxy it never reaches the gateway port.
async fn ssh_host_now(config: &Config) -> Check {
    let (ssh, ssh_source) = match config.ssh_host() {
        Some(h) => (Some(h), source_label(config, "server_ssh_host")),
        None => (config.server_host().filter(|h| !h.is_empty()), "SERVER_DOMAIN".to_string()),
    };
    let port = config.reverse_server_ssh_port.clone();
    match ssh {
        None => check("ssh_host", "SSH host", Status::Info, "not set: scripts and SSH configs use the name the browser opened Telepy at. Set SERVER_DOMAIN (and SSH_SERVER_DOMAIN when the web name goes through a proxy)"),
        Some(host) => ssh_host_check(&crate::ssh_host::lookup(&host).await, &port, &ssh_source),
    }
}

/// 相依服務（guacd 與 kasm 同時問）。/ Companion services (guacd and kasm asked at the same time).
async fn service_checks(config: &Config) -> Vec<Check> {
    let guacd = async {
        match tcp_reachable(&config.guacd_addr, Duration::from_secs(3)).await {
            Ok(()) => check("guacd", "guacd (remote desktop)", Status::Ok, config.guacd_addr.clone()),
            // 指紋不含系統錯誤字（逾時 / 拒絕連線會來回變），連不到同一個位址就是同一個問題。
            // The OS error text (timed out / refused flips back and forth) stays out of the fingerprint: same address, same problem.
            Err(e) => check("guacd", "guacd (remote desktop)", Status::Warn, format!("cannot reach {}: {e}. Remote desktop will not work; start the guacd service", config.guacd_addr)).fp(&["unreachable", &config.guacd_addr]),
        }
    };
    let kasm = async {
        let health = format!("{}/healthz", config.kasm_api.trim_end_matches('/'));
        let http = match reqwest::Client::builder().timeout(Duration::from_secs(4)).build() {
            Ok(http) => http,
            Err(e) => return check("kasm", "kasm-browser (remote browser)", Status::Warn, format!("cannot check {health}: the HTTP client cannot start: {e}")),
        };
        match http.get(&health).send().await {
            Ok(r) if r.status().is_success() => check("kasm", "kasm-browser (remote browser)", Status::Ok, config.kasm_api.clone()),
            Ok(r) => check("kasm", "kasm-browser (remote browser)", Status::Warn, format!("{health} answered {}", r.status())),
            Err(e) => check("kasm", "kasm-browser (remote browser)", Status::Warn, format!("cannot reach {health}: {e}. The remote browser will not work")).fp(&["unreachable", &health]),
        }
    };
    let (guacd, kasm) = tokio::join!(guacd, kasm);
    vec![guacd, kasm]
}

/// GeoIP、裝置載體、OUI（兩份資料的讀檔在 blocking 執行緒上同時跑）。
/// GeoIP, device carriers, OUI (both data files are read on blocking threads at the same time).
async fn dataset_checks(config: &Config) -> Vec<Check> {
    let (geo_dir, oui_dir) = (config.geoip_dir.clone(), config.oui_dir.clone());
    let geo = tokio::task::spawn_blocking(move || geoip_check(&geo_dir, &oui_dir));
    let oui_dir = config.oui_dir.clone();
    let oui = tokio::task::spawn_blocking(move || oui_check(&oui_dir));
    let carriers = carriers_check(config);
    let (geo, oui) = tokio::join!(geo, oui);
    vec![
        geo.unwrap_or_else(|e| check("geoip", "GeoIP", Status::Warn, format!("the check itself failed: {e}"))),
        carriers,
        oui.unwrap_or_else(|e| check("oui", "OUI vendors", Status::Warn, format!("the check itself failed: {e}"))),
    ]
}

/// GeoIP：裝了沒、多舊（用中的檔的建置時間；DB-IP 看 `.release` 是哪個月）。/ GeoIP: installed, and how old.
fn geoip_check(geoip_dir: &Path, oui_dir: &Path) -> Check {
    let now = chrono::Utc::now();
    let geo = crate::geoip::GeoIp::load(geoip_dir);
    let oui = crate::oui::Oui::default();
    let items = crate::datasets::inspect(geoip_dir, oui_dir, &geo, &oui, now);
    let release = |id: &str| items.iter().find(|i| i.id == id).and_then(|i| i.release.clone());
    let (country, asn) = geo.in_use();
    // DB-IP 的月份只說 Telepy 自己的檔；用中的是 MaxMind 的就看建置日期。/ The month only describes Telepy's own DB-IP file.
    let own = |u: &Option<crate::geoip::InUse>, id: &str| u.as_ref().filter(|u| u.file == crate::datasets::geoip_file(id)).and_then(|_| release(id));
    let (rc, ra) = (own(&country, "country"), own(&asn, "asn"));
    match crate::datasets::geoip_freshness(country.as_ref(), asn.as_ref(), (rc.as_deref(), ra.as_deref()), geoip_dir, now) {
        crate::datasets::Freshness::Missing => check("geoip", "GeoIP", Status::Info, "not installed (optional): IPs show without country / network. Download it on Server health → Companion services (IP and vendor data), or run telepy-server geoip in the backend container"),
        crate::datasets::Freshness::Fresh(d) => check("geoip", "GeoIP", Status::Ok, d),
        crate::datasets::Freshness::Stale(d, built) => check("geoip", "GeoIP", Status::Warn, d).fp(&["stale", &built]),
    }
}

/// 推播的 VAPID 金鑰：只讀，不產生（沒有 = 第一次用到時才產生）。/ The push VAPID key: read only, never created here.
fn push_check(config: &Config) -> Check {
    let path = crate::push::key_path(config);
    match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => check("push", "push notifications", Status::Info, format!("no VAPID key yet: {} is created the first time someone opens Preferences → Notifications", path.display())),
        Err(e) => check("push", "push notifications", Status::Fail, format!("cannot read {}: {e}", path.display())).fp(&["unreadable"]),
        Ok(text) => match crate::push::vapid::VapidKey::parse(&text) {
            Ok(k) => check("push", "push notifications", Status::Ok, format!("VAPID key in {} (public key {}…); keep it in backups: a new key ends every device's subscription", path.display(), k.public_key().get(..16).unwrap_or_default())),
            Err(e) => check("push", "push notifications", Status::Fail, format!("{} is not a VAPID key ({e}): restore it from a backup, or delete it so Telepy makes a new one (every device then turns push on again)", path.display())).fp(&["broken"]),
        },
    }
}

/// 裝置載體：快取了哪些平台的；沒有的第一次有裝置要時從 release 頁抓。/ Device carriers: which platforms are cached.
fn carriers_check(config: &Config) -> Check {
    let carriers = match reqwest::Client::builder().build().map_err(anyhow::Error::from).and_then(|http| crate::carriers::Carriers::new(config, http)) {
        Ok(c) => c,
        Err(e) => return check("carriers", "device carriers", Status::Warn, format!("cannot be checked: {e}")),
    };
    let have = carriers.cached_targets();
    let total = crate::carriers::TARGETS.len();
    if have.is_empty() {
        check("carriers", "device carriers", Status::Info, format!("none cached in {} yet: a device's first web-port install fetches its platform's telepy-carrier from {} (prefetch with telepy-server fetch-carriers; devices without one use python3 or the SSH port only); releases must be signed with: {}", carriers.dir().display(), carriers.releases(), carriers.keys_description()))
    } else {
        let list = carriers.cached_versions().into_iter().map(|(t, v)| format!("{t} ({})", v.as_deref().unwrap_or("hand-placed"))).collect::<Vec<_>>().join(", ");
        check("carriers", "device carriers", Status::Ok, format!("{} of {total} platforms cached in {}: {list}", have.len(), carriers.dir().display())).fp(&[&have.len().to_string()])
    }
}

/// OUI 廠商表：裝了沒、多舊。/ The OUI vendor list: installed, and how old.
fn oui_check(oui_dir: &Path) -> Check {
    let oui = crate::oui::Oui::load(oui_dir);
    let oui_modified = std::fs::metadata(oui_dir.join(crate::oui::FILE)).ok().and_then(|m| m.modified().ok()).map(chrono::DateTime::<chrono::Utc>::from);
    match crate::datasets::oui_freshness(oui.len(), oui_modified, oui_dir, chrono::Utc::now()) {
        crate::datasets::Freshness::Missing => check("oui", "OUI vendors", Status::Info, "not installed (optional): LAN hosts show no NIC vendor. Download it on Server health → Companion services (IP and vendor data), or run telepy-server oui in the backend container"),
        crate::datasets::Freshness::Fresh(d) => check("oui", "OUI vendors", Status::Ok, d),
        crate::datasets::Freshness::Stale(d, date) => check("oui", "OUI vendors", Status::Warn, d).fp(&["stale", &date]),
    }
}

/// 最近登入記到的來源 IP：全是內部位址 = 前面的代理把真實位址弄丟了（或層數設錯）。
/// Recent sign-in addresses: all internal = a proxy in front loses the real address (or the hop count is off).
async fn client_address_check(config: &Config, db: Option<&Db>) -> Option<Check> {
    let db = db?;
    let since = crate::util::db_time(chrono::Utc::now().minus(crate::util::span::days(30)));
    let ips: Vec<String> = sqlx::query_scalar("SELECT ip FROM telepy_sign_in_event WHERE ip IS NOT NULL AND at >= ? ORDER BY id DESC LIMIT 50")
        .bind(since)
        .fetch_all(&db.read)
        .await
        .unwrap_or_default();
    let header = config.client_ip_header_name();
    let mut setting = format!("client_ip_hops={} ({})", config.client_ip_hops().setting(), source_label(config, "client_ip_hops"));
    if let Some(h) = &header {
        setting = format!("client_ip_header={h} ({}), {setting}", source_label(config, "client_ip_header"));
    }
    let cf = config.client_ip_cloudflare();
    if cf != crate::server_settings::Cloudflare::Auto {
        setting.push_str(&format!(", client_ip_cloudflare={}", cf.as_str()));
    }
    let (status, detail, key) = client_addresses(&ips, config.client_ip_hops(), header.as_deref(), &setting);
    Some(check("client_addresses", "client addresses", status, detail).fp(&[&key]))
}

/// 審計鏈這一項，現在驗（伺服器狀態頁的重新封存也用它拿指紋與驗證結果；驗證失敗 = 沒有結果）；`far` 同
/// [`db::audit_chain::verify_telling`]。/ The audit-log check, verified now; also used by the Server health page's re-seal for the fingerprint
/// and the report (None when verification itself failed). `far`: as in [`db::audit_chain::verify_telling`].
pub async fn audit_log_check(db: &Db, far: impl Fn(u64, u64) + Send + Sync + 'static) -> (Check, Option<db::audit_chain::Report>) {
    let at = chrono::Utc::now();
    audit_log_checked(db::audit_chain::verify_telling(db, far).await.map(|report| db::audit_chain::Verified { report, at }))
}

/// `checked_at` = 那次驗證的時間。/ `checked_at` = when that verification ran.
fn audit_log_checked(verified: anyhow::Result<db::audit_chain::Verified>) -> (Check, Option<db::audit_chain::Report>) {
    let at = verified.as_ref().ok().map(|v| v.at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    let (mut c, report) = audit_log_result(verified.map(|v| v.report));
    c.checked_at = at;
    (c, report)
}

fn audit_log_result(verified: anyhow::Result<db::audit_chain::Report>) -> (Check, Option<db::audit_chain::Report>) {
    match verified {
        Ok(r) if r.ok => {
            let rows: u64 = r.tables.iter().map(|t| t.checked).sum();
            let foreign: u64 = r.tables.iter().map(|t| t.checkpoints_foreign).sum();
            let mut extra = if foreign > 0 { format!("; {foreign} checkpoints from another database skipped") } else { String::new() };
            // 最近一次重新封存（時間是 RFC 3339，同一格式可直接比大小）。/ The latest re-seal (RFC 3339 sorts as text).
            if let Some(last) = r.tables.iter().filter_map(|t| t.last_reseal.as_ref()).max_by(|a, b| a.at.cmp(&b.at)) {
                extra.push_str(&format!("; re-sealed {} by {}", last.at.get(..10).unwrap_or(&last.at), last.username));
            }
            (check("audit_log", "audit log", Status::Ok, format!("hash chain intact ({rows} rows checked{extra})")), Some(r))
        }
        Ok(r) => {
            let failing: Vec<&db::audit_chain::TableReport> = r.tables.iter().filter(|t| !t.ok).collect();
            // 鏈本身的問題與外部錨點的問題分開列：只列最早的一個時，後來的竄改會躲在舊的錨點不符後面。
            // Chain and checkpoint problems are listed separately: naming only the earliest one let a later edit hide
            // behind an old checkpoint mismatch.
            let broken: Vec<String> = failing.iter().map(|t| audit_problem(t)).collect();
            let mut detail = format!("changed after it was written: {}", broken.join("; "));
            let foreign: u64 = r.tables.iter().map(|t| t.checkpoints_foreign).sum();
            if foreign > 0 {
                detail.push_str(&format!(". {foreign} checkpoints from another database skipped"));
            }
            if failing.iter().any(|t| matches!(t.reason.as_deref(), Some("checkpoint_mismatch" | "checkpoint_missing"))) {
                detail.push_str(". If this database was restored or replaced, older lines in audit-anchors.log belong to the previous one.");
            }
            detail.push_str(" Once the cause is known, an admin can re-seal the chain on the Server health page.");
            let fp = db::audit_chain::fingerprint(&r);
            (check("audit_log", "audit log", Status::Fail, detail).fp(&[&fp]), Some(r))
        }
        Err(e) => (check("audit_log", "audit log", Status::Warn, format!("cannot verify: {e:#}")), None),
    }
}

/// 一張表的問題，人看的：鏈本身（某列被改、順序被換）與外部錨點（不符 / 不見了）各一句。
/// One table's problem in words: the chain itself and the external checkpoints, one clause each.
pub fn audit_problem(t: &db::audit_chain::TableReport) -> String {
    let mut parts = Vec::new();
    if let (Some(id), Some(reason)) = (t.chain_broken_at, t.chain_reason.as_deref()) {
        let more = if t.chain_issues > 1 { format!(", {} rows in all", t.chain_issues) } else { String::new() };
        parts.push(format!("row {id} ({reason}{more})"));
    }
    if let (Some(id), Some(reason)) = (t.checkpoint_broken_at, t.checkpoint_reason.as_deref()) {
        let more = if t.checkpoints_mismatched > 1 { format!(", {} checkpoints", t.checkpoints_mismatched) } else { String::new() };
        parts.push(format!("checkpoint at row {id} ({reason}{more})"));
    }
    if parts.is_empty() {
        parts.push(format!("row {} ({})", t.broken_at.map(|b| b.to_string()).unwrap_or_else(|| "?".into()), t.reason.clone().unwrap_or_default()));
    }
    format!("{}: {}", t.table, parts.join(", "))
}

/// 純函式：最近登入的來源 IP 有幾個是公網位址。第三個值 = 指紋用（設定 + 排序後的內部位址，不含會變的筆數）。
/// How many recent sign-in addresses are public. The third value feeds the fingerprint: the setting plus the
/// sorted internal addresses, never the counts (they change with every sign-in).
/// 一個設定由誰決定，給人看的：環境變數名稱 / `site setting` / `default`。/ Who decides a value, for people.
/// SSH 主機的檢查（解析結果已經有了，純函式）。/ The SSH host check, from a finished lookup (pure).
fn ssh_host_check(l: &crate::ssh_host::Lookup, port: &str, source: &str) -> Check {
    use crate::ssh_host::{verdict, Verdict};
    let host = l.host.as_str();
    let addrs = l.addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    match verdict(l, host, false) {
        Verdict::Local => check("ssh_host", "SSH host", Status::Info, format!("{host} ({source}): only this machine can connect; devices elsewhere need a public name")).fp(&[host]),
        Verdict::Unresolved => check(
            "ssh_host",
            "SSH host",
            Status::Warn,
            format!("{host} ({source}) does not resolve: {}. Devices and laptops are told to connect to this name", l.error.as_deref().unwrap_or("no address")),
        )
        .fp(&[host, "unresolved"]),
        Verdict::SshProxied => check(
            "ssh_host",
            "SSH host",
            Status::Fail,
            format!(
                "{host} ({source}) resolves to Cloudflare ({addrs}): its proxy only carries web ports, so devices and laptops cannot reach the SSH port {port} through it. Give SSH a name that goes straight to this server: SSH_SERVER_DOMAIN in .env or Site settings → Server → SSH host"
            ),
        )
        .fp(&[host, "cloudflare"]),
        _ => check("ssh_host", "SSH host", Status::Ok, format!("{host}:{port} ({source}) → {addrs}; no Cloudflare address (other proxies cannot be detected)")).fp(&[host]),
    }
}

fn source_label(config: &Config, key: &str) -> String {
    use crate::server_settings::Source;
    match config.effective(key).1 {
        Source::Env => crate::server_settings::env_var(key).unwrap_or("env").to_string(),
        Source::Setting => "site setting".into(),
        Source::Default => "default".into(),
    }
}

/// `described` = 給人看的設定（含來源）；指紋鍵只看生效的值，寫法跟以前一樣，確認過的結果才不會因為改成在網站設定裡設就失效。
/// `described` = the settings for people (with their source); the fingerprint key holds only the values in effect,
/// written as before, so an acknowledgement survives moving a value from .env to the site setting.
fn client_addresses(ips: &[String], hops: crate::client_ip::Hops, header: Option<&str>, described: &str) -> (Status, String, String) {
    let hops = hops.setting();
    let key_setting = match header {
        Some(h) => format!("CLIENT_IP_HEADER={h}, TRUSTED_PROXY_HOPS={hops}"),
        None => format!("TRUSTED_PROXY_HOPS={hops}"),
    };
    let setting = described.to_string();
    let parsed: Vec<std::net::IpAddr> = ips.iter().filter_map(|ip| ip.parse().ok()).collect();
    if parsed.is_empty() {
        return (Status::Info, format!("no sign-ins with an address in the last 30 days ({setting})"), key_setting);
    }
    // 全是本機（loopback）= 在伺服器上自己登入／本機開發，看不出位址路徑。/ All loopback = signing in on the server itself, so the address path can't be judged.
    if parsed.iter().all(|ip| crate::geoip::scope(*ip) == crate::geoip::Scope::Loopback) {
        return (Status::Info, format!("the last {} sign-ins were all from this machine (loopback), so the address path can't be judged from them ({setting}). If people sign in from elsewhere too, a proxy on this machine is replacing their address: check \"How Telepy sees your address\" from another computer", parsed.len()), key_setting);
    }
    let internal: Vec<&std::net::IpAddr> = parsed.iter().filter(|ip| crate::geoip::scope(**ip) != crate::geoip::Scope::Public).collect();
    if internal.len() < parsed.len() {
        return (Status::Ok, format!("{} of the last {} sign-ins came from public addresses ({setting})", parsed.len().saturating_sub(internal.len()), parsed.len()), key_setting);
    }
    let mut distinct: Vec<String> = internal.iter().map(|ip| ip.to_string()).collect();
    distinct.sort();
    distinct.dedup();
    let key = format!("{key_setting}|{}", distinct.join(","));
    (
        Status::Warn,
        format!(
            "all of the last {} sign-ins came from internal addresses ({}; {setting}): a proxy in front of Telepy replaces the visitor's address. \"How Telepy sees your address\" on Admin → Server health shows each hop and what to change",
            parsed.len(),
            distinct.into_iter().take(3).collect::<Vec<_>>().join(", ")
        ),
        key,
    )
}

/// 有沒有沒被確認的 ✗。/ Whether anything failed that nobody acknowledged.
pub fn failed(checks: &[Check]) -> bool {
    checks.iter().any(|c| c.status == Status::Fail && c.ack.is_none())
}

/// 人看的文字。/ Human-readable report.
pub fn render(checks: &[Check]) -> String {
    let width = checks.iter().map(|c| c.name.chars().count()).max().unwrap_or(0);
    let mut s = String::new();
    for c in checks {
        let ack = match &c.ack {
            Some(a) => format!(" (acknowledged by {} {}: {})", a.by, a.at.get(..10).unwrap_or(&a.at), a.note),
            None => String::new(),
        };
        s.push_str(&format!("  {} {:<width$}  {}{ack}\n", c.status.symbol(), c.name, c.detail, width = width));
    }
    let count = |st: Status| checks.iter().filter(|c| c.status == st).count();
    let acked = checks.iter().filter(|c| c.ack.is_some()).count();
    let acked = if acked > 0 { format!(", {acked} acknowledged") } else { String::new() };
    s.push_str(&format!("\n{} ok, {} note(s), {} warning(s), {} failure(s){acked}\n", count(Status::Ok), count(Status::Info), count(Status::Warn), count(Status::Fail)));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_lines_kept_waiting_are_told_after_a_minute() {
        let kept = |rows, secs| Some(db::audit_chain::KeptWaiting { rows, long: Duration::from_secs(secs), since: 1_800_000_000 });
        for (waiting, want) in [
            (None, None),
            (kept(1, 59), None),
            (kept(1, 60), Some("busy. 1 new line of the audit log waits to be written, and has for 1 minute")),
            (kept(3, 7_300), Some("busy. 3 new lines of the audit log wait to be written, the first of them for 121 minutes")),
        ] {
            let said = rows_kept_waiting(waiting);
            assert_eq!(said.as_ref().map(|(said, since)| (said.split(':').next().unwrap_or_default(), *since)), want.map(|want| (want, 1_800_000_000)), "{waiting:?}");
        }
    }

    #[test]
    fn client_addresses_warn_when_every_sign_in_is_internal() {
        use crate::client_ip::Hops;
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ca = |ips: &[String], h: Hops, hd: Option<&str>| client_addresses(ips, h, hd, &format!("client_ip_hops={} (TRUSTED_PROXY_HOPS)", h.setting()));
        assert_eq!(ca(&v(&[]), Hops::Fixed(2), None).0, Status::Info);
        // 指紋鍵不含筆數：多一筆同樣的內部位址不變，換一個位址就變。/ The key ignores counts but not the addresses.
        let k = |a: &[&str]| ca(&v(a), Hops::Fixed(2), None).2;
        assert_eq!(k(&["172.19.0.1"]), k(&["172.19.0.1", "172.19.0.1"]));
        assert_ne!(k(&["172.19.0.1"]), k(&["172.19.0.1", "10.0.0.2"]));
        assert_ne!(k(&["172.19.0.1"]), ca(&v(&["172.19.0.1"]), Hops::Fixed(1), None).2);
        assert_eq!(ca(&v(&["172.19.0.1", "198.51.100.7"]), Hops::Fixed(2), None).0, Status::Ok);
        let (s, d, _) = ca(&v(&["172.19.0.1", "172.19.0.1"]), Hops::Fixed(2), None);
        assert_eq!(s, Status::Warn);
        assert!(d.contains("172.19.0.1;") && d.contains("client_ip_hops=2 (TRUSTED_PROXY_HOPS)") && d.contains("Server health"), "{d}");
        let (s, d, _) = ca(&v(&["127.0.0.1", "::1"]), Hops::Auto, None);
        assert_eq!(s, Status::Info);
        assert!(d.contains("loopback"), "{d}");
        assert_eq!(ca(&v(&["127.0.0.1", "192.168.1.5"]), Hops::Auto, None).0, Status::Warn);
        assert_eq!(ca(&v(&["192.168.1.5"]), Hops::Auto, None).0, Status::Warn);
        // 指紋鍵的寫法跟以前一樣（不管值來自 .env 還是網站設定）。/ The key is written as before, wherever the value comes from.
        let (_, _, key) = ca(&v(&["10.0.0.9"]), Hops::Auto, Some("CF-Connecting-IP"));
        assert!(key.starts_with("CLIENT_IP_HEADER=CF-Connecting-IP, TRUSTED_PROXY_HOPS=auto|"), "{key}");
    }

    #[test]
    fn render_and_summary() {
        let checks = vec![check("a", "a", Status::Ok, "fine"), check("longer_name", "longer name", Status::Warn, "hmm"), check("b", "b", Status::Info, "note")];
        let s = render(&checks);
        assert!(s.contains("  ✓ a            fine\n"), "{s}");
        assert!(s.contains("  ! longer name  hmm\n"), "{s}");
        assert!(s.ends_with("1 ok, 1 note(s), 1 warning(s), 0 failure(s)\n"), "{s}");
        assert!(!failed(&checks));
        assert!(failed(&[check("x", "x", Status::Fail, "")]));
    }

    #[test]
    fn audit_problem_names_both_the_chain_and_the_checkpoints() {
        let t = db::audit_chain::TableReport {
            table: "telepy_gateway_event".into(),
            ok: false,
            checked: 12,
            first_id: Some(1),
            last_id: Some(12),
            unhashed_before: 0,
            broken_at: Some(1),
            reason: Some("checkpoint_mismatch".into()),
            checkpoints_checked: 3,
            checkpoints_mismatched: 2,
            chain_broken_at: Some(4),
            chain_reason: Some("hash_mismatch".into()),
            chain_issues: 1,
            checkpoint_broken_at: Some(1),
            checkpoint_reason: Some("checkpoint_mismatch".into()),
            checkpoints_foreign: 0,
            checkpoints_retired: 0,
            last_reseal: None,
        };
        assert_eq!(audit_problem(&t), "telepy_gateway_event: row 4 (hash_mismatch), checkpoint at row 1 (checkpoint_mismatch, 2 checkpoints)");
        let only_cp = db::audit_chain::TableReport { chain_broken_at: None, chain_reason: None, chain_issues: 0, checkpoints_mismatched: 1, ..t.clone() };
        assert_eq!(audit_problem(&only_cp), "telepy_gateway_event: checkpoint at row 1 (checkpoint_mismatch)");
        let older = db::audit_chain::TableReport { chain_broken_at: None, chain_reason: None, checkpoint_broken_at: None, checkpoint_reason: None, ..t };
        assert_eq!(audit_problem(&older), "telepy_gateway_event: row 1 (checkpoint_mismatch)");
    }

    #[test]
    fn ssh_host_on_cloudflare_fails() {
        use crate::ssh_host::Lookup;
        let l = |h: &str, ips: &[&str]| Lookup { host: h.into(), addresses: ips.iter().map(|i| i.parse().unwrap()).collect(), error: None };
        let c = ssh_host_check(&l("t.example.com", &["104.21.35.8"]), "56767", "SERVER_DOMAIN");
        assert_eq!(c.status, Status::Fail);
        assert!(c.detail.contains("SSH_SERVER_DOMAIN") && c.detail.contains("56767"), "{}", c.detail);
        let c = ssh_host_check(&l("ssh.example.com", &["114.34.69.11"]), "56767", "SSH_SERVER_DOMAIN");
        assert_eq!((c.status, c.detail.as_str()), (Status::Ok, "ssh.example.com:56767 (SSH_SERVER_DOMAIN) → 114.34.69.11; no Cloudflare address (other proxies cannot be detected)"));
        // 指紋只看主機與結論，輪替的位址不會讓確認失效。/ The fingerprint ignores rotating addresses.
        assert_eq!(c.fingerprint, ssh_host_check(&l("ssh.example.com", &["114.34.69.12"]), "56767", "SSH_SERVER_DOMAIN").fingerprint);
        let missing = Lookup { host: "nope.example.com".into(), addresses: vec![], error: Some("no address".into()) };
        assert_eq!(ssh_host_check(&missing, "22", "site setting").status, Status::Warn);
        assert_eq!(ssh_host_check(&l("localhost", &[]), "22", "SERVER_DOMAIN").status, Status::Info);
    }

    #[test]
    fn fingerprint_is_stable_and_bounded() {
        let a = fingerprint(&["ab", "c"]);
        assert_eq!(a.len(), 16);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(a, fingerprint(&["ab", "c"]));
        assert_ne!(a, fingerprint(&["a", "bc"]));
        // 預設 = id|狀態|detail；狀態一變指紋就變。/ Default covers id, status and detail.
        assert_ne!(check("x", "x", Status::Warn, "d").fingerprint, check("x", "x", Status::Fail, "d").fingerprint);
        assert_ne!(check("x", "x", Status::Warn, "d").fingerprint, check("x", "x", Status::Warn, "e").fingerprint);
        // 覆寫：detail 裡的數字不算，狀態照算。/ An override ignores the detail but still counts the status.
        assert_eq!(check("t", "t", Status::Warn, "1 of 3").fp(&["1"]).fingerprint, check("t", "t", Status::Warn, "1 of 9").fp(&["1"]).fingerprint);
        assert_ne!(check("t", "t", Status::Warn, "1").fp(&["1"]).fingerprint, check("t", "t", Status::Fail, "1").fp(&["1"]).fingerprint);
    }

    fn row(id: &str, fp: &str) -> AckRow {
        AckRow { check_id: id.into(), fingerprint: fp.into(), status: "warn".into(), note: "known".into(), user_id: Some(1), username: "admin".into(), at: "2026-10-30T01:02:03Z".into() }
    }

    #[test]
    fn acks_match_by_fingerprint_and_resolved_ones_go() {
        let mut checks = vec![check("a", "a", Status::Warn, "x"), check("b", "b", Status::Fail, "y"), check("c", "c", Status::Ok, "fine"), check("d", "d", Status::Warn, "z")];
        let stored = vec![row("a", &checks[0].fingerprint.clone()), row("b", "0000000000000000"), row("c", "whatever")];
        let resolved = apply_acks(&mut checks, &stored);
        assert_eq!(resolved, vec!["c".to_string()]);
        assert_eq!(checks[0].ack.as_ref().map(|a| a.by.as_str()), Some("admin"));
        assert!(checks[0].stale_ack.is_none());
        assert!(checks[1].ack.is_none() && checks[1].stale_ack.is_some());
        assert!(checks[2].ack.is_none() && checks[2].stale_ack.is_none());
        assert!(checks[3].ack.is_none() && checks[3].stale_ack.is_none());
        // 確認過的 ✗ 不算失敗；沒確認的才算。/ An acknowledged failure no longer fails the run.
        assert!(failed(&checks));
        checks[1].ack = checks[1].stale_ack.take();
        assert!(!failed(&checks));
        let s = render(&checks);
        assert!(s.contains("x (acknowledged by admin 2026-10-30: known)"), "{s}");
        assert!(s.ends_with("1 ok, 0 note(s), 2 warning(s), 1 failure(s), 2 acknowledged\n"), "{s}");
    }

    #[test]
    fn writable_probe_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        writable(dir.path()).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
