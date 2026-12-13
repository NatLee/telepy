//! 登入紀錄：`GET /api/auth/sign-ins`（自己的）與 `GET /api/user/users/{id}/sign-ins`（管理員看任何人）。
//! 寫入點在各登入流程（帳密 / Google / passkey / 2FA），經 [`record`]。
//! Sign-in history: your own, and any user's for admins. Written by the login flows through [`record`].

use crate::util::TimeMath;
use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::Json;
use serde_json::{json, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::auth::AuthUser;
use crate::client_ip::ClientMeta;
use crate::db::{self, sign_ins::{NewSignIn, SignIn}};
use crate::error::{ApiError, ApiResult};
use crate::geoip::GeoIp;
use crate::state::AppState;
use crate::util::db_to_iso_utc_z;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(mine)).routes(routes!(for_user))
}

const DEFAULT_LIMIT: i64 = 20;
const MAX_LIMIT: i64 = 200;

/// 一次登入嘗試的結果。/ The outcome of one sign-in attempt.
pub struct Attempt<'a> {
    pub method: &'a str,
    pub second_factor: Option<&'a str>,
    pub ok: bool,
    pub reason: Option<&'a str>,
}

impl<'a> Attempt<'a> {
    pub fn ok(method: &'a str, second_factor: Option<&'a str>) -> Self {
        Self { method, second_factor, ok: true, reason: None }
    }
    pub fn failed(method: &'a str, second_factor: Option<&'a str>, reason: &'a str) -> Self {
        Self { method, second_factor, ok: false, reason: Some(reason) }
    }
}

/// 這次成功登入的國家 / 瀏覽器在 90 天內沒出現過嗎（`auth::devices::is_new_device`）。查不到紀錄就當不是。
/// Is this successful sign-in's country or browser new within 90 days? A failed lookup counts as no.
async fn new_device(state: &AppState, user_id: i64, meta: &ClientMeta) -> bool {
    use crate::auth::devices::{is_new_device, ua_family, Seen, SEEN_WINDOW_DAYS};
    let since = crate::util::db_time(chrono::Utc::now().minus(crate::util::span::days(SEEN_WINDOW_DAYS)));
    let Ok(rows) = db::sign_ins::recent_ok(&state.db, user_id, &since).await else { return false };
    let seen = |ip: Option<&str>, ua: Option<&str>| Seen { country: country_of(&state.geoip, ip), family: ua_family(ua) };
    let history: Vec<Seen> = rows.iter().map(|(ip, ua)| seen(ip.as_deref(), ua.as_deref())).collect();
    is_new_device(&history, &seen(meta.ip.as_deref(), meta.user_agent.as_deref()))
}

fn country_of(geo: &GeoIp, ip: Option<&str>) -> Option<String> {
    geo.json(ip).get("country").and_then(Value::as_str).map(str::to_string)
}

/// 記一筆；寫不進去只記 log，不影響登入本身。成功而且是新裝置 → `SIGN-IN-NEW-DEVICE` 通知 + webhook。
/// Best effort: a failed write never blocks the login. A successful sign-in from a new device also notifies.
pub async fn record(state: &AppState, user_id: i64, meta: &ClientMeta, a: Attempt<'_>) {
    let fresh = a.ok && new_device(state, user_id, meta).await;
    let row = NewSignIn {
        user_id,
        ok: a.ok,
        method: a.method,
        second_factor: a.second_factor,
        ip: meta.ip.as_deref(),
        user_agent: meta.user_agent.as_deref(),
        reason: a.reason,
    };
    if let Err(e) = db::sign_ins::insert(&state.db, &row).await {
        tracing::warn!(user_id, error = %e, "cannot record sign-in");
    }
    let username = db::users::by_id(&state.db, user_id).await.ok().flatten().map(|u| u.username).unwrap_or_default();
    let geo = state.geoip.json(meta.ip.as_deref());
    state.webhooks.emit(
        crate::webhooks::Event::new(if a.ok { crate::webhooks::Kind::AccountSignIn } else { crate::webhooks::Kind::AccountSignInFailed })
            .to([user_id], None)
            .data(json!({
                "user": username,
                "method": a.method,
                "second_factor": a.second_factor,
                "reason": a.reason,
                "ip": meta.ip,
                "country": geo.get("country").cloned().unwrap_or(Value::Null),
                "user_agent": meta.user_agent,
            })),
    );
    if fresh {
        let device = crate::auth::devices::ua_family(meta.user_agent.as_deref());
        let country = geo.get("country").cloned().unwrap_or(Value::Null);
        tracing::info!(user = %username, ip = ?meta.ip, device = ?device, "sign-in from a new device");
        state.hub.notify_user(
            user_id,
            &json!({
                "action": "SIGN-IN-NEW-DEVICE",
                "ip": meta.ip,
                "geo": geo,
                "device": device,
                "user_agent": meta.user_agent,
                "method": a.method,
                "second_factor": a.second_factor,
                "at": crate::util::db_to_iso_utc_z(&crate::util::now_db()),
            }),
        );
        state.webhooks.emit(
            crate::webhooks::Event::new(crate::webhooks::Kind::AccountSignInNewDevice)
                .to([user_id], None)
                .data(json!({
                    "user": username,
                    "method": a.method,
                    "second_factor": a.second_factor,
                    "ip": meta.ip,
                    "country": country,
                    "device": device,
                    "user_agent": meta.user_agent,
                }))
                .link("/tunnels"),
        );
    }
}

/// 一台裝置在某段時間用過的公網位址。/ A public address a device used during a period.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceSpan {
    pub tunnel_id: i64,
    pub name: String,
    pub ip: String,
    pub from: chrono::NaiveDateTime,
    /// None = 還連著。/ None = still connected.
    pub to: Option<chrono::NaiveDateTime>,
}

/// 連線前後各放寬這麼久：裝置重連的空檔、登入與連線紀錄的時間差。/ Slack around a connection: reconnect gaps, clock skew.
const SPAN_SLACK_MINUTES: i64 = 60;
/// 一筆登入最多列幾台。/ At most this many devices per sign-in.
const MAX_DEVICES: usize = 3;

/// 純函式：這次登入的位址，跟哪些裝置「當時」的公網位址相同（同一個 NAT 後面，通常就是同一個地方）。
/// 只看時間對得上的連線——浮動 IP 之後會發給別人，不能拿現在的位址去對一個月前的登入。
/// Pure: the devices whose public address at that time equals the sign-in's (behind the same NAT, usually the same
/// place). Only connections that overlap in time count: a dynamic address is later handed to someone else.
pub fn devices_at(at: chrono::NaiveDateTime, ip: &str, spans: &[DeviceSpan]) -> Vec<(i64, String)> {
    let slack = crate::util::span::minutes(SPAN_SLACK_MINUTES);
    let mut out: Vec<(i64, String)> = Vec::new();
    for s in spans {
        let overlaps = s.from.minus(slack) <= at && s.to.is_none_or(|to| at <= to.plus(slack));
        if s.ip == ip && overlaps && !out.iter().any(|(id, _)| *id == s.tunnel_id) {
            out.push((s.tunnel_id, s.name.clone()));
        }
    }
    out.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then(a.0.cmp(&b.0)));
    out.truncate(MAX_DEVICES);
    out
}

/// `viewer` 看得到位址的裝置（跟隧道列表的 `endpoint` 同一道門檻）從這些位址連上來的紀錄。
/// The connections from these addresses of devices whose address `viewer` may see (the tunnel list's `endpoint` gate).
async fn device_spans(state: &AppState, viewer: &db::users::User, ips: &[String]) -> ApiResult<Vec<DeviceSpan>> {
    if ips.is_empty() {
        return Ok(Vec::new());
    }
    let rows = db::tunnel_sessions::from_addresses(&state.db, ips).await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let tunnels = db::tunnels::visible_to(&state.db, viewer.id).await?;
    let (my_shares, _) = db::sharing::permission_context(&state.db, viewer.id).await?;
    let with_accounts = db::sharing::tunnels_with_allowed_usernames(&state.db, viewer.id).await?;
    let names: HashMap<i64, &str> = tunnels
        .iter()
        .filter(|t| {
            let eff = crate::permissions::effective(viewer.id, t.user_id, my_shares.get(&t.id).map(String::as_str));
            crate::permissions::can_see_endpoint(eff, with_accounts.contains(&t.id), viewer.is_superuser)
        })
        .map(|t| (t.id, t.host_friendly_name.as_str()))
        .collect();
    Ok(rows
        .into_iter()
        .filter_map(|(tunnel_id, ip, from, to)| {
            let name = names.get(&tunnel_id)?.to_string();
            let from = crate::util::parse_db_datetime(&from)?;
            Some(DeviceSpan { tunnel_id, name, ip, from, to: to.as_deref().and_then(crate::util::parse_db_datetime) })
        })
        .collect())
}

fn is_public(ip: &str) -> bool {
    ip.parse::<std::net::IpAddr>().is_ok_and(|a| crate::geoip::scope(a) == crate::geoip::Scope::Public)
}

fn sign_in_json(e: &SignIn, geo: &GeoIp, spans: &[DeviceSpan]) -> Value {
    // 內部位址（代理 / Docker 把來源換掉了）對誰都一樣，不拿來對。/ An internal address is the same for everyone: never matched.
    let devices = match (e.ip.as_deref().filter(|ip| is_public(ip)), crate::util::parse_db_datetime(&e.at)) {
        (Some(ip), Some(at)) => devices_at(at, ip, spans),
        _ => Vec::new(),
    };
    json!({
        "devices": devices.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
        "id": e.id,
        "at": db_to_iso_utc_z(&e.at),
        "ok": e.ok,
        "method": e.method,
        "second_factor": e.second_factor,
        "ip": e.ip,
        "geo": geo.json(e.ip.as_deref()),
        "user_agent": e.user_agent,
        "reason": e.reason,
    })
}

/// `viewer` = 在看的人（自己，或看別人紀錄的管理員）：`devices` 只列這個人本來就看得到位址的裝置。
/// `viewer` is who is looking (yourself, or the admin reading someone's history): `devices` only names devices
/// whose address that person may see anyway.
async fn list(state: &AppState, viewer: &db::users::User, user_id: i64, q: &HashMap<String, String>) -> ApiResult<Json<Value>> {
    let limit = q.get("limit").and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let rows = db::sign_ins::for_user(&state.db, user_id, limit).await?;
    let mut ips: Vec<String> = rows.iter().filter_map(|e| e.ip.clone()).filter(|ip| is_public(ip)).collect();
    ips.sort();
    ips.dedup();
    let spans = device_spans(state, viewer, &ips).await?;
    Ok(Json(Value::Array(rows.iter().map(|e| sign_in_json(e, &state.geoip, &spans)).collect())))
}

#[utoipa::path(get, path = "/api/auth/sign-ins", tag = "Login", security(("bearer" = [])), params(("limit" = Option<i64>, Query, description = "Default 20, max 200")), responses((status = 200, description = "Your recent sign-ins (successful and failed), newest first; kept 90 days", body = Vec<super::schemas::SignInEvent>)))]
async fn mine(State(state): State<AppState>, AuthUser(user): AuthUser, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    list(&state, &user, user.id, &q).await
}

#[utoipa::path(get, path = "/api/user/users/{id}/sign-ins", tag = "User Management", security(("bearer" = [])), params(("id" = i64, Path), ("limit" = Option<i64>, Query, description = "Default 20, max 200")), responses((status = 200, description = "That user's recent sign-ins, newest first (admins only)", body = Vec<super::schemas::SignInEvent>), (status = 403, body = super::schemas::ErrorBody), (status = 404, body = super::schemas::ErrorBody)))]
async fn for_user(State(state): State<AppState>, AuthUser(me): AuthUser, Path(id): Path<i64>, Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    if !me.is_superuser {
        return Err(ApiError::forbidden("Permission denied. Only administrators can view sign-in history."));
    }
    db::users::by_id(&state.db, id).await?.ok_or_else(ApiError::drf_not_found)?;
    list(&state, &me, id, &q).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> chrono::NaiveDateTime {
        crate::util::parse_db_datetime(s).unwrap()
    }

    fn span(id: i64, name: &str, ip: &str, from: &str, to: Option<&str>) -> DeviceSpan {
        DeviceSpan { tunnel_id: id, name: name.into(), ip: ip.into(), from: t(from), to: to.map(t) }
    }

    #[test]
    fn a_sign_in_matches_devices_that_had_its_address_at_that_time() {
        let spans = [
            span(1, "office-pi", "203.0.113.9", "2026-11-01 08:00:00", Some("2026-11-01 18:00:00")),
            span(1, "office-pi", "203.0.113.9", "2026-11-02 08:00:00", None),
            span(2, "Garage", "203.0.113.9", "2026-11-01 09:00:00", Some("2026-11-01 10:00:00")),
            span(3, "elsewhere", "198.51.100.1", "2026-11-01 08:00:00", None),
        ];
        let at = |s: &str| devices_at(t(s), "203.0.113.9", &spans);
        assert_eq!(at("2026-11-01 09:30:00"), vec![(2, "Garage".to_string()), (1, "office-pi".to_string())], "by name, each device once");
        assert_eq!(at("2026-11-01 12:00:00"), vec![(1, "office-pi".to_string())]);
        // 前後各一小時的寬限；再遠就不算。/ An hour of slack either side, no more.
        assert_eq!(at("2026-11-01 07:10:00").len(), 1);
        assert_eq!(at("2026-11-01 18:50:00").len(), 1);
        assert!(at("2026-11-01 06:00:00").is_empty());
        assert!(at("2026-11-01 20:00:00").is_empty(), "the address may belong to someone else by then");
        // 還連著的那次沒有結束時間。/ A connection that is still up has no end.
        assert_eq!(at("2026-12-25 00:00:00"), vec![(1, "office-pi".to_string())]);
        assert!(devices_at(t("2026-11-01 12:00:00"), "192.0.2.1", &spans).is_empty());
        let many: Vec<DeviceSpan> = (1..=5).map(|i| span(i, &format!("d{i}"), "203.0.113.9", "2026-11-01 08:00:00", None)).collect();
        assert_eq!(devices_at(t("2026-11-01 12:00:00"), "203.0.113.9", &many).len(), MAX_DEVICES);
        assert!(is_public("203.0.113.9") && !is_public("172.19.0.1") && !is_public("junk"));
    }
}
