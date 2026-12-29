//! REST handlers，依 Django app 分檔。每個檔案的回應形狀/狀態碼/錯誤字串都對照原 view。
//! REST handlers grouped by the Django app they replace; shapes mirror the original views.

pub mod access;
pub mod access_requests;
pub mod admin_cli;
pub mod ai;
pub mod api_tokens;
pub mod machine_tokens;
pub mod app;
pub mod auth;
pub mod carriers;
pub mod datasets;
pub mod browser;
pub mod proxy;
pub mod command_rules;
pub mod credentials;
pub mod desktop;
pub mod detached;
pub mod device_install;
pub mod device_keys;
pub mod doc;
pub mod first_proof;
pub mod groups;
pub mod health;
pub mod health_stats;
pub mod address_sources;
pub mod ssh_host;
pub mod host_keys;
pub mod join;
pub mod rejoin_run;
pub mod lan;
pub mod lan_files;
pub mod logs;
pub mod mfa;
pub mod notify;
pub mod notify_prefs;
pub mod push;
pub mod oauth;
pub mod oidc;
pub mod passwords;
pub mod personal_groups;
pub mod recordings;
pub mod registrations;
pub mod terminal_detach;
pub mod remote_browser;
pub mod reverse_keys;
pub mod rustdesk;
pub mod schemas;
pub mod scripts;
pub mod serialize;
pub mod sessions;
pub mod sftp;
pub mod sharing;
pub mod sign_ins;
pub mod snippets;
pub mod web_sessions;
pub mod site_settings;
pub mod step_up;
pub mod terminal_profile;
pub mod shell_history;
pub mod terminal_schemes;
pub mod tunnel_log;
pub mod tunnels;
pub mod user_keys;
pub mod usernames;
pub mod users;
pub mod webhooks;
pub mod whoami;

use axum::body::{Body as Content, Bytes};
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request};
use axum::http::{Method, StatusCode};
use serde::de::DeserializeOwned;

use crate::error::ApiError;

/// JSON body extractor：解析失敗回 DRF 風格的 400 `{"detail": "JSON parse error - ..."}`。非 JSON content-type 當成什麼都沒送（同
/// Django `request.data`）。標了 JSON 又沒有內容的，**只有 DELETE** 當成空的：它本來就不帶東西，而網頁的 `apiFetch` 每個請求都標
/// JSON（「作廢連結」就是這樣送的）。別的請求標了 JSON 就是有話要說，沒有內容是忘了帶，照樣 400：當成空的，改設定會清掉或放寬
/// 沒提到的（預設帳號、金鑰只限某個帳號），動作會照預設做下去（核准多久、要不要登出每個瀏覽器）。
/// The JSON body extractor; what can't be parsed gets DRF's 400 `{"detail": "JSON parse error - ..."}`. A content type other
/// than JSON counts as nothing sent (as Django's `request.data`). Marked as JSON without a body is empty **for a DELETE only**: it
/// carries nothing by nature, and the web's `apiFetch` marks every request as JSON ("Cancel link" is sent that way). Any other
/// request marked as JSON had something to say, so without a body it forgot it and stays a 400: taken as empty, an update would
/// clear or widen what it doesn't mention (the default account, a key's limit to one account), and an action would go ahead with
/// the defaults (how long an approval lasts, whether every browser is signed out).
pub struct AppJson<T>(pub T);

impl<S, T> FromRequest<S> for AppJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Default,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let (parts, body) = req.into_parts();
        let may_be_empty = parts.method == Method::DELETE;
        let bytes = match Bytes::from_request(Request::from_parts(parts.clone(), body), state).await {
            Ok(bytes) if bytes.is_empty() && may_be_empty => return Ok(AppJson(T::default())),
            Ok(bytes) => bytes,
            // body 超過上限（預設 2 MiB）：413，不是 400。/ A body over the limit (2 MiB by default): 413, not 400.
            Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => return Err(ApiError::detail(StatusCode::PAYLOAD_TOO_LARGE, "The request body is too large.")),
            Err(e) => return Err(ApiError::detail(StatusCode::BAD_REQUEST, e.body_text())),
        };
        match axum::Json::<T>::from_request(Request::from_parts(parts, Content::from(bytes)), state).await {
            Ok(axum::Json(v)) => Ok(AppJson(v)),
            Err(JsonRejection::MissingJsonContentType(_)) => Ok(AppJson(T::default())),
            Err(JsonRejection::JsonSyntaxError(e)) => Err(ApiError::detail(
                StatusCode::BAD_REQUEST,
                format!("JSON parse error - {}", e.body_text()),
            )),
            Err(JsonRejection::JsonDataError(e)) => Err(ApiError::detail(StatusCode::BAD_REQUEST, e.body_text())),
            Err(e) => Err(ApiError::detail(StatusCode::BAD_REQUEST, e.body_text())),
        }
    }
}

/// `serde_json::Value` 版本：空 body → `{}`（方便逐欄位用 `json_str`/`json_i64` 取值）。
pub type Body = AppJson<serde_json::Value>;

pub fn body_object(v: &serde_json::Value) -> serde_json::Value {
    if v.is_object() {
        v.clone()
    } else {
        serde_json::json!({})
    }
}

/// 列表端點的 `?scope=`：`mine`（預設，每個人都一樣 —— 管理員也只看到自己的）或 `all`（只有管理員，給管理區的頁面）。
/// The `?scope=` of the list endpoints: `mine` (the default, the same for everyone — admins too) or `all` (admins
/// only, for the admin section's pages).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewScope {
    Mine,
    All,
}

impl ViewScope {
    /// 解析並檢查權限：非管理員要 `all` = 403 `admin_only`，認不得的值 = 400。
    /// Parse and check: `all` from a non-admin is 403 `admin_only`, an unknown value 400.
    pub fn parse(raw: Option<&str>, is_superuser: bool) -> crate::error::ApiResult<Self> {
        match raw.map(str::trim) {
            None | Some("") | Some("mine") => Ok(Self::Mine),
            Some("all") if is_superuser => Ok(Self::All),
            Some("all") => Err(crate::error::ApiError::new(
                axum::http::StatusCode::FORBIDDEN,
                serde_json::json!({ "error": "Only administrators can see everyone's records.", "code": "admin_only" }),
            )),
            Some(_) => Err(crate::error::ApiError::bad_request("scope must be mine or all")),
        }
    }
}

#[cfg(test)]
mod view_scope_tests {
    use super::ViewScope;

    #[test]
    fn mine_is_the_default_and_all_needs_an_admin() {
        assert_eq!(ViewScope::parse(None, true).unwrap(), ViewScope::Mine);
        assert_eq!(ViewScope::parse(Some("mine"), true).unwrap(), ViewScope::Mine);
        assert_eq!(ViewScope::parse(Some("all"), true).unwrap(), ViewScope::All);
        assert_eq!(ViewScope::parse(Some("all"), false).unwrap_err().status, axum::http::StatusCode::FORBIDDEN);
        assert_eq!(ViewScope::parse(Some("everything"), true).unwrap_err().status, axum::http::StatusCode::BAD_REQUEST);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::CONTENT_TYPE;
    use serde_json::{json, Value};

    /// 標了 JSON 又沒有內容的，只有 DELETE 收（網頁的 `apiFetch` 每個請求都標 JSON，不帶內容的 DELETE 也是）。別的都有話要說：沒有內容
    /// 就是忘了帶，當成空的會照預設做下去、或把存著的清掉。
    /// Marked as JSON without a body is taken from a DELETE only (the web's `apiFetch` marks every request as JSON, a DELETE that
    /// carries nothing too). Anything else had something to say: without a body it forgot it, and taken as empty it would go
    /// ahead with the defaults, or clear what is saved.
    #[tokio::test]
    async fn only_a_delete_marked_as_json_may_come_without_its_body() {
        let broken = "JSON parse error - ";
        for (what, method, content_type, body, want) in [
            ("a DELETE marked as JSON, no body", Method::DELETE, Some("application/json"), "", Ok(Value::Null)),
            ("an action marked as JSON, no body", Method::POST, Some("application/json"), "", Err((400, broken))),
            ("an update marked as JSON, no body", Method::PATCH, Some("application/json"), "", Err((400, broken))),
            ("a replacement marked as JSON, no body", Method::PUT, Some("application/json"), "", Err((400, broken))),
            ("a DELETE not marked, no body", Method::DELETE, None, "", Ok(Value::Null)),
            ("an action not marked, no body", Method::POST, None, "", Ok(Value::Null)),
            ("a body", Method::PATCH, Some("application/json; charset=utf-8"), "{\"a\": 1}", Ok(json!({ "a": 1 }))),
            ("half a body", Method::POST, Some("application/json"), "{\"a\":", Err((400, broken))),
            ("blanks only", Method::DELETE, Some("application/json"), " ", Err((400, broken))),
            ("something that isn't JSON", Method::DELETE, Some("text/plain"), "hello", Ok(Value::Null)),
        ] {
            let mut req = Request::builder().method(method).uri("/");
            if let Some(kind) = content_type {
                req = req.header(CONTENT_TYPE, kind);
            }
            let got = AppJson::<Value>::from_request(req.body(axum::body::Body::from(body)).unwrap(), &()).await;
            match (got, want) {
                (Ok(AppJson(v)), Ok(want)) => assert_eq!(v, want, "{what}"),
                (Err(e), Err((status, begins))) => {
                    assert_eq!(e.status.as_u16(), status, "{what}");
                    assert!(e.body["detail"].as_str().is_some_and(|d| d.starts_with(begins)), "{what}: {}", e.body);
                }
                (Ok(AppJson(v)), Err(_)) => panic!("{what}: taken as {v}"),
                (Err(e), Ok(_)) => panic!("{what}: refused with {}", e.body),
            }
        }
    }
}
