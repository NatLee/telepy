//! 改存取的是誰、從哪裡來、確認過是本人沒有。/ Who changes access, by what way in, and whether they confirmed it's them.

use axum::extract::FromRequestParts;
use axum::http::{request::Parts, HeaderMap};
use serde::{Deserialize, Serialize};

use super::asked::Asked;
use crate::auth::api_tokens::SHARE;
use crate::auth::extractor::{only_asks, AuthUser, Delegated};
use crate::auth::mcp::{token_name, Credential, McpPrincipal};
use crate::db::{oauth::Client, users::User};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::{api, step_up};

/// 從哪裡來。/ The way in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Via {
    Web,
    /// `telepy login` 的登入。`host` 是 CLI 自己說的電腦名稱；用代碼登入的（`verified` = false）沒有人對過。
    /// A `telepy login` sign-in. `host` is the computer's name as the CLI says it; with a code (`verified` = false) nobody checked it.
    Cli { host: String, sign_in: i64, verified: bool },
    /// 個人 API token。/ A personal API token.
    Token { name: String },
    /// 通道 token：拿著它的是那條通道上的一個身分，不是人。/ A tunnel token: what holds it is an identity on that tunnel, not a person.
    TunnelToken { name: String },
    /// 其他連進來的 app。名稱是它自己取的，同名的靠編號分。/ Another connected app. It named itself, so the number tells two of one name apart.
    App { name: String, sign_in: i64 },
    /// 公司帳號同步（SSO、SCIM）。/ The company directory (SSO, SCIM).
    Directory { provider: String },
    /// 期限到了。/ An end came.
    Time,
    /// 伺服器上的 `telepy-server` 指令。/ The `telepy-server` command on the server itself.
    Console,
}

impl Via {
    /// 看呼叫者拿的是什麼；是登入的話，再看它登記成哪個 app。/ From what the caller holds and, for a sign-in, the app it registered as.
    fn of(p: &McpPrincipal) -> Via {
        let name = || token_name(&p.client_name).to_string();
        match p.credential {
            Credential::Web(_) => Via::Web,
            Credential::Token(_) if p.machine => Via::TunnelToken { name: name() },
            Credential::Token(_) => Via::Token { name: name() },
            Credential::Grant(sign_in) => Via::sign_in(p.app.as_ref(), &p.client_name, sign_in),
        }
    }

    /// 已連接的 app 或 `telepy login` 的一次登入：看它登記成什麼；登記不見了就照它的名稱。
    /// One sign-in of a connected app or of `telepy login`: from what it registered as; without its registration, by its name.
    pub fn sign_in(app: Option<&Client>, name: &str, sign_in: i64) -> Via {
        match app.and_then(|c| Some((c.cli_host()?, c.device))) {
            Some((host, by_code)) => Via::Cli { host, sign_in, verified: !by_code },
            None => Via::App { name: name.to_string(), sign_in },
        }
    }
}

/// 可以跟著一件之後才做的事存起來（一行加入的指令）：存的只說是誰，確認過沒有、能不能分享不會跟著回來。
/// Can be kept with something that is done later (a join command): what is kept only says who, and neither a confirmation nor the
/// right to share comes back with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Actor {
    /// (編號, 名字)；同步、時間、主控台沒有人。/ (id, name); nobody for the directory, time and the console.
    pub person: Option<(i64, String)>,
    pub via: Via,
    /// 這 15 分鐘內用第二因素確認過是本人。/ Confirmed with a second factor in the last 15 minutes.
    #[serde(skip)]
    pub confirmed: bool,
    /// 手上的 token 或登入拿到了 `tunnels:share`；網頁和自己會發生的一直都可以。
    /// The token or sign-in in hand holds `tunnels:share`; the web, and what happens by itself, always may.
    #[serde(skip)]
    pub may_share: bool,
}

impl Actor {
    /// 在網頁上的這個人，還沒確認過是本人。/ This person, on the web, nothing confirmed yet.
    pub fn web(id: i64, name: &str) -> Actor {
        Actor { person: Some((id, name.to_string())), via: Via::Web, confirmed: false, may_share: true }
    }

    /// 這個請求是誰、從哪裡來、確認過沒有（只有網頁確認得了）、能不能分享。
    /// Who makes this request, by what way in, whether they confirmed it's them (only the web can), and whether they may share.
    pub fn of(state: &AppState, me: &User, caller: &Delegated, headers: &HeaderMap) -> Actor {
        match &caller.0 {
            Some(p) => Actor::delegated(p),
            None => Actor { confirmed: step_up::allows(true, &state.step_up, me.id, api::step_up::token(headers)), ..Actor::web(me.id, &me.username) },
        }
    }

    /// 一把 token、一個 app 或 `telepy login` 替這個人做的。在請求裡確認是本人，只有網頁做得到。
    /// What a token, an app or `telepy login` does for this person. Confirming in the request that it's them is something only the web can.
    pub fn delegated(p: &McpPrincipal) -> Actor {
        let via = Via::of(p);
        let may_share = via == Via::Web || p.has_scope(SHARE);
        Actor { via, may_share, ..Actor::web(p.user.id, &p.user.username) }
    }

    pub fn directory(provider: &str) -> Actor {
        Actor { via: Via::Directory { provider: provider.to_string() }, ..Actor::time() }
    }

    pub fn time() -> Actor {
        Actor { person: None, via: Via::Time, confirmed: false, may_share: true }
    }

    /// 在伺服器上下指令的人：看得到整台機器的人，不必再證明什麼。/ Whoever runs a command on the server: they hold the whole machine, with nothing left to prove.
    pub fn console() -> Actor {
        Actor { via: Via::Console, ..Actor::time() }
    }

    /// 這個人的編號，要記在別的表裡的時候用；同步、時間、主控台沒有。/ The person's id, for a column that keeps it; none for the directory, time and the console.
    pub fn id(&self) -> Option<i64> {
        self.person.as_ref().map(|(id, _)| *id)
    }

    /// 這個人的名字，給 webhook 的 `by`。/ The person's name, for a webhook's `by`.
    pub fn name(&self) -> Option<&str> {
        self.person.as_ref().map(|(_, name)| name.as_str())
    }

    /// 就是這個人自己。/ Whether it is this very person.
    pub fn is(&self, id: i64) -> bool {
        self.id() == Some(id)
    }

    /// 這個請求自己帶了第二因素（`telepy admin users`、管理網頁的再確認）。
    /// The request itself carried a second factor (`telepy admin users`, a re-authentication on an admin page).
    pub fn confirmed(self) -> Actor {
        Actor { confirmed: true, ..self }
    }
}

/// 會在稽核日誌留下一行的路由用它，不用 `AuthUser`：誰，從哪裡來的。
/// What a route that leaves a line in the audit log takes instead of `AuthUser`: who, and by what way in.
pub struct Doer(pub User, pub Actor);

impl Doer {
    /// 一把 token、一個 app 替這個人做的（[`Actor::delegated`]）。/ What a token or an app does for this person ([`Actor::delegated`]).
    pub fn delegated(p: &McpPrincipal) -> Doer {
        Doer(p.user.clone(), Actor::delegated(p))
    }
}

impl FromRequestParts<AppState> for Doer {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        // 順序不能換：`AuthUser` 認出 token 之後，`Delegated` 才讀得到。/ In this order: `Delegated` reads what `AuthUser` found out about the token.
        let AuthUser(me) = AuthUser::from_request_parts(parts, state).await?;
        let caller = Delegated::from_request_parts(parts, state).await?;
        let actor = Actor::of(state, &me, &caller, &parts.headers);
        Ok(Doer(me, actor))
    }
}

/// 會改到存取的路由用它：[`Doer`]，再加上是不是只問會怎樣。路由沒有用到最後一樣的話編譯器會說，所以不會有哪一條把「只是問問」
/// 當成真的做了。
/// What a route that changes access takes: a [`Doer`], and whether they only ask what it would do. The compiler tells when a
/// route leaves the last one unused, so none takes a question for the real thing.
pub struct Acting(pub User, pub Actor, pub Asked);

impl FromRequestParts<AppState> for Acting {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        let Doer(me, actor) = Doer::from_request_parts(parts, state).await?;
        let asked = Asked::of(&parts.uri)?;
        if asked.only() {
            // 只有走到這裡的路由聽得懂 `dry_run`，所以由這裡記：回答是什麼都一樣，什麼都沒有做。
            // Only a route that gets here knows `dry_run`, so it is noted here: whatever the answer is, nothing is done.
            only_asks(parts);
        }
        Ok(Acting(me, actor, asked))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::mcp::{machine_client_name, token_client_name, Credential, McpPrincipal};
    use crate::db::oauth::Client;
    use crate::db::users::User;

    fn principal(credential: Credential, client_name: &str, app: Option<Client>) -> McpPrincipal {
        let user = User {
            id: 2,
            password: String::new(),
            last_login: None,
            is_superuser: false,
            username: "alice".into(),
            last_name: String::new(),
            email: String::new(),
            is_staff: false,
            is_active: true,
            date_joined: String::new(),
            first_name: String::new(),
        };
        McpPrincipal { credential, client_name: client_name.into(), app, ..McpPrincipal::web(user, None) }
    }
    fn client(name: &str, redirect_uris: &str, device: bool) -> Client {
        Client {
            client_id: "c1".into(),
            client_secret_hash: None,
            client_name: name.into(),
            redirect_uris: redirect_uris.into(),
            token_endpoint_auth_method: "none".into(),
            client_uri: None,
            logo_uri: None,
            created_at: String::new(),
            device,
        }
    }

    #[test]
    fn the_way_in_is_read_from_what_the_caller_holds() {
        let loopback = r#"["http://127.0.0.1/callback"]"#;
        let cli = |host: &str, verified| Via::Cli { host: host.into(), sign_in: 41, verified };
        let grant = Credential::Grant(41);
        let signed_in = |name: &str, redirect_uris: &str, device: bool| principal(grant, name, Some(client(name, redirect_uris, device)));
        let app = || Via::App { name: "telepy CLI (natlee-mbp)".into(), sign_in: 41 };
        let cases = [
            ("a web sign-in on a route apps use", principal(Credential::Web(2), "Telepy web sign-in", None), Via::Web),
            ("an API token", principal(Credential::Token(5), &token_client_name("ci \"nightly\""), None), Via::Token { name: "ci \"nightly\"".into() }),
            ("a tunnel token", McpPrincipal { machine: true, ..principal(Credential::Token(5), &machine_client_name("backup"), None) }, Via::TunnelToken { name: "backup".into() }),
            ("telepy login in a browser", signed_in("telepy CLI (natlee-mbp)", loopback, false), cli("natlee-mbp", true)),
            ("telepy login with a code", signed_in("telepy CLI (natlee-mbp)", "[]", true), cli("natlee-mbp", false)),
            ("a CLI that does not say its computer", signed_in("telepy CLI", loopback, false), cli("", true)),
            ("another app", signed_in("notes", r#"["https://notes.example/cb"]"#, false), Via::App { name: "notes".into(), sign_in: 41 }),
            // 自稱是 CLI、回呼卻到別人的網站：不是 CLI。/ Calls itself the CLI but returns to a website: not the CLI.
            ("something that calls itself the CLI", signed_in("telepy CLI (natlee-mbp)", r#"["https://evil.example/cb"]"#, false), app()),
            ("an app whose registration is gone", principal(grant, "telepy CLI (natlee-mbp)", None), app()),
        ];
        for (what, caller, want) in cases {
            assert_eq!(Via::of(&caller), want, "{what}");
        }
    }
}
