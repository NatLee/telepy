//! simplejwt 相容的 HS256 token：claims `{token_type, exp, iat, jti, user_id}`。
//! 用同一把 SECRET_KEY 簽，切換當下既有 token 不失效。效期不住在這裡：登入 / 續期時由網站設定決定
//! （`auth::sessions`），refresh token 另帶 `sid` = `telepy_web_session` 的列（舊 token 沒有，續期時補開）。
//! simplejwt-compatible HS256 tokens signed with the same SECRET_KEY as the Django backend. Lifetimes are
//! not stored here: the site settings decide them at issue time (`auth::sessions`); a refresh token also
//! carries `sid`, its `telepy_web_session` row (tokens from before the upgrade have none and get one on renewal).

use std::time::Duration;

use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub token_type: String,
    pub exp: i64,
    pub iat: i64,
    pub jti: String,
    pub user_id: i64,
    /// 這顆 token 屬於哪個登入 session（`telepy_web_session.id`）。refresh 與 access token 都帶（access token 用來
    /// 讓撤銷立刻生效、標出「這個瀏覽器」）；升級前的 token 與測試直接簽的 access token 沒有。
    /// The sign-in session (`telepy_web_session.id`) this token belongs to. Both refresh and access tokens carry it
    /// (on access tokens it makes a revocation bite at once and marks "this browser"); absent on pre-upgrade tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sid: Option<i64>,
}

/// MCP（OAuth 2.1）access token 的 claims。`token_type` 與網頁的 `access` 不同，所以兩種 token 互不通用：
/// MCP token 打不了 REST、網頁 token 也打不了 `/mcp`。/ Claims of an MCP access token; the distinct
/// `token_type` keeps MCP and web tokens from being accepted in each other's place.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpClaims {
    pub token_type: String,
    pub exp: i64,
    pub iat: i64,
    pub jti: String,
    pub user_id: i64,
    pub grant_id: i64,
    pub client_id: String,
    pub scope: String,
    pub aud: String,
    /// 和它一起給的 refresh token（雜湊）：看得出那一把到了沒有、作廢了沒有（`oauth::renewal`）。有這一欄之前簽的沒有。
    /// The refresh token it was given with (its hash): tells whether that one arrived, and whether it is void (`oauth::renewal`). Absent from those signed before there was this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<String>,
}

/// [`Jwt::mcp_access`] 要簽進去的。/ What [`Jwt::mcp_access`] signs.
pub struct McpAccess<'a> {
    pub user_id: i64,
    pub grant_id: i64,
    pub client_id: &'a str,
    pub scope: &'a str,
    pub aud: &'a str,
    pub refresh: &'a str,
}

pub const MCP_TOKEN_TYPE: &str = "mcp_access";

#[derive(Clone)]
pub struct Jwt {
    enc: EncodingKey,
    dec: DecodingKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenType {
    Access,
    Refresh,
}

impl TokenType {
    fn as_str(self) -> &'static str {
        match self {
            TokenType::Access => "access",
            TokenType::Refresh => "refresh",
        }
    }
}

impl Jwt {
    pub fn new(secret: &str) -> Self {
        Self {
            enc: EncodingKey::from_secret(secret.as_bytes()),
            dec: DecodingKey::from_secret(secret.as_bytes()),
        }
    }

    /// 簽任意 claims（`auth::sessions` 與測試用；一般請走 `access` / `refresh`）。
    /// Sign arbitrary claims (`auth::sessions` and tests; normally go through `access` / `refresh`).
    pub fn encode_claims(&self, claims: &Claims) -> String {
        self.sign(claims)
    }

    // HS256 的金鑰是任意長度的位元組、claims 是純欄位的 struct：`encode` 的錯誤（金鑰型別不合、序列化失敗）在這裡發生不了。
    // The HS256 key is bytes of any length and the claims are structs of plain fields: neither of `encode`'s errors
    // (a key of the wrong kind, a failed serialisation) can happen here.
    #[allow(clippy::expect_used)]
    fn sign<T: Serialize>(&self, claims: &T) -> String {
        encode(&Header::new(Algorithm::HS256), claims, &self.enc).expect("HS256 encoding cannot fail")
    }

    /// 從現在起 `lifetime` 有效、不屬於任何登入 session 的 access token（測試 / 工具用）。
    /// An access token valid for `lifetime` from now, bound to no sign-in session (tests and tools).
    pub fn access(&self, user_id: i64, lifetime: Duration) -> String {
        self.access_in(user_id, None, lifetime)
    }

    /// 綁在登入 session `sid` 上的 access token：session 一撤銷，它在到期前也不能用了。
    /// An access token bound to sign-in session `sid`: once the session is revoked it stops working before it expires.
    pub fn access_in(&self, user_id: i64, sid: Option<i64>, lifetime: Duration) -> String {
        let now = chrono::Utc::now().timestamp();
        self.encode_claims(&Claims {
            token_type: TokenType::Access.as_str().to_string(),
            exp: now.saturating_add(lifetime.as_secs() as i64),
            iat: now,
            jti: crate::util::uuid_hex(),
            user_id,
            sid,
        })
    }

    /// 綁在 session `sid` 上的 refresh token；`jti` / `iat` / `exp` 由呼叫端給，所以同一個 session 狀態
    /// 可以重發出一模一樣的 token（兩個分頁同時續期時）。
    /// A refresh token bound to session `sid`; the caller supplies `jti` / `iat` / `exp`, so the same
    /// session state re-mints a byte-identical token (two tabs renewing at once).
    pub fn refresh(&self, user_id: i64, sid: i64, jti: &str, iat: i64, exp: i64) -> String {
        self.encode_claims(&Claims { token_type: TokenType::Refresh.as_str().to_string(), exp, iat, jti: jti.to_string(), user_id, sid: Some(sid) })
    }

    /// 驗簽 + exp + token_type。/ Verify signature, expiry and token type.
    pub fn verify(&self, token: &str, kind: TokenType) -> Result<Claims, jsonwebtoken::errors::Error> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.leeway = 0;
        validation.validate_exp = true;
        validation.required_spec_claims.clear();
        validation.required_spec_claims.insert("exp".to_string());
        let data = decode::<Claims>(token, &self.dec, &validation)?;
        if data.claims.token_type != kind.as_str() {
            return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
        }
        Ok(data.claims)
    }

    pub fn mcp_access(&self, a: McpAccess<'_>, lifetime: Duration) -> String {
        let now = chrono::Utc::now().timestamp();
        let claims = McpClaims {
            token_type: MCP_TOKEN_TYPE.to_string(),
            exp: now.saturating_add(lifetime.as_secs() as i64),
            iat: now,
            jti: crate::util::uuid_hex(),
            user_id: a.user_id,
            grant_id: a.grant_id,
            client_id: a.client_id.to_string(),
            scope: a.scope.to_string(),
            aud: a.aud.to_string(),
            refresh: Some(a.refresh.to_string()),
        };
        self.sign(&claims)
    }

    /// 驗簽 + exp + `token_type == mcp_access`。`aud` 只記錄不比對（只有一個 resource，而且反向代理後的
    /// host 可能與客戶端看到的不同）。/ Verify an MCP access token; `aud` is recorded but not compared.
    pub fn verify_mcp(&self, token: &str) -> Result<McpClaims, jsonwebtoken::errors::Error> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.leeway = 0;
        validation.validate_aud = false;
        validation.required_spec_claims.clear();
        validation.required_spec_claims.insert("exp".to_string());
        let data = decode::<McpClaims>(token, &self.dec, &validation)?;
        if data.claims.token_type != MCP_TOKEN_TYPE {
            return Err(jsonwebtoken::errors::ErrorKind::InvalidToken.into());
        }
        Ok(data.claims)
    }

    /// `/token/verify`：任一型別皆可（simplejwt 的 UntypedToken）。
    pub fn verify_any(&self, token: &str) -> Result<Claims, jsonwebtoken::errors::Error> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.leeway = 0;
        validation.required_spec_claims.clear();
        validation.required_spec_claims.insert("exp".to_string());
        Ok(decode::<Claims>(token, &self.dec, &validation)?.claims)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_type_check() {
        let j = Jwt::new("k");
        let now = chrono::Utc::now().timestamp();
        let a = j.access(7, Duration::from_secs(60));
        let r = j.refresh(7, 42, "abc", now, now + 120);
        let c = j.verify(&a, TokenType::Access).unwrap();
        assert_eq!((c.user_id, c.sid), (7, None));
        assert!(j.verify(&a, TokenType::Refresh).is_err());
        let c = j.verify(&r, TokenType::Refresh).unwrap();
        assert_eq!((c.token_type.as_str(), c.sid, c.jti.as_str(), c.exp), ("refresh", Some(42), "abc", now + 120));
        assert_eq!(j.refresh(7, 42, "abc", now, now + 120), r, "the same session state mints the same token");
        assert!(Jwt::new("other").verify(&a, TokenType::Access).is_err());
        let bound = j.access_in(7, Some(42), Duration::from_secs(60));
        assert_eq!(j.verify(&bound, TokenType::Access).unwrap().sid, Some(42), "an access token names its session");
        // 升級前的 refresh token 沒有 sid，照樣驗得過。/ A pre-upgrade refresh token (no sid) still verifies.
        let legacy = j.encode_claims(&Claims { token_type: "refresh".into(), exp: now + 60, iat: now, jti: "x".into(), user_id: 7, sid: None });
        assert_eq!(j.verify(&legacy, TokenType::Refresh).unwrap().sid, None);
    }

    #[test]
    fn mcp_tokens_do_not_mix_with_web_tokens() {
        let j = Jwt::new("k");
        let says = |scope| McpAccess { user_id: 7, grant_id: 3, client_id: "cid", scope, aud: "https://t.example/mcp", refresh: "abc" };
        let m = j.mcp_access(says("tunnels:read"), Duration::from_secs(60));
        let c = j.verify_mcp(&m).unwrap();
        assert_eq!((c.user_id, c.grant_id, c.scope.as_str(), c.refresh.as_deref()), (7, 3, "tunnels:read", Some("abc")));
        // 升級前簽的沒說是跟哪一把 refresh token 一起給的，照樣驗得過。/ One signed before the upgrade doesn't say which refresh token it came with, and still verifies.
        let legacy = j.sign(&McpClaims { refresh: None, ..c });
        assert_eq!(j.verify_mcp(&legacy).unwrap().refresh, None);
        assert!(j.verify(&m, TokenType::Access).is_err(), "an MCP token must not pass as a web access token");
        assert!(j.verify_mcp(&j.access(7, Duration::from_secs(60))).is_err(), "a web access token must not pass as an MCP token");
        let expired = j.mcp_access(says(""), Duration::from_secs(0));
        std::thread::sleep(Duration::from_millis(1100));
        assert!(j.verify_mcp(&expired).is_err());
    }
}
