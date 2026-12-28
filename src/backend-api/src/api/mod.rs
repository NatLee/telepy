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

/// JSON body extractor，解析失敗回 DRF 風格的 400 `{"detail": "JSON parse error - ..."}`。
/// 沒有內容就是什麼都沒送（Django `request.data` 對空 body 回空 dict），標頭怎麼寫都一樣：網頁的 `apiFetch` 每個請求都標
/// JSON，不帶內容的 DELETE 也是。非 JSON content-type 一樣當成沒送。**標了 JSON 的修改（PUT、PATCH）例外**：它一定有要寫的
/// 東西，沒有內容就是忘了帶，照樣是 400。當成空的，沒提到的就都清掉或放寬了（金鑰只限某個帳號、分享給人的是哪些帳號、預設帳號）。
/// The JSON body extractor; what can't be parsed gets DRF's 400 `{"detail": "JSON parse error - ..."}`. No body means
/// nothing was sent (as Django's `request.data`), whatever the header says: the web's `apiFetch` marks every request as
/// JSON, a DELETE that carries nothing too. A content type other than JSON counts as nothing sent as well. **Not so for an
/// update (PUT, PATCH) marked as JSON:** that one always has something to write, so without a body it forgot it and stays a
/// 400. Taken as empty, it would clear or widen whatever it doesn't mention (a key's limit to one account, the accounts a
/// share allows, the default account).
pub struct AppJson<T>(pub T);

impl<S, T> FromRequest<S> for AppJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned + Default,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let (parts, body) = req.into_parts();
        let writes = matches!(parts.method, Method::PUT | Method::PATCH);
        let bytes = match Bytes::from_request(Request::from_parts(parts.clone(), body), state).await {
            Ok(bytes) if bytes.is_empty() && !writes => return Ok(AppJson(T::default())),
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

    /// 沒有內容就是什麼都沒送，標頭怎麼寫都一樣：網頁的 `apiFetch` 每個請求都標 JSON，不帶內容的 DELETE 也是。修改（PUT、PATCH）
    /// 不是這樣：沒有內容就是忘了帶，當成空的會把存著的清掉。
    /// No body means nothing was sent, whatever the header says: the web's `apiFetch` marks every request as JSON, a
    /// DELETE without a body too. Not for an update (PUT, PATCH): without a body it forgot what to write, and taken as
    /// empty it would clear what is saved.
    #[tokio::test]
    async fn a_request_without_a_body_is_an_empty_one_unless_it_writes() {
        let broken = "JSON parse error - ";
        for (what, method, content_type, body, want) in [
            ("a DELETE marked as JSON, no body", Method::DELETE, Some("application/json"), "", Ok(Value::Null)),
            ("an action marked as JSON, no body", Method::POST, Some("application/json"), "", Ok(Value::Null)),
            ("an update marked as JSON, no body", Method::PATCH, Some("application/json"), "", Err((400, broken))),
            ("a replacement marked as JSON, no body", Method::PUT, Some("application/json"), "", Err((400, broken))),
            ("not marked, no body", Method::DELETE, None, "", Ok(Value::Null)),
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
