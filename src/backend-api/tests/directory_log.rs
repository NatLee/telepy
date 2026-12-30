//! 公司帳號同步（SCIM）改了什麼，稽核日誌就有一行：哪一個提供者、對誰、改了什麼。同一份資料每隔幾分鐘再送一次是它平常的
//! 樣子，那沒有改變什麼，就沒有那一行。網站永遠留得住一位管理員，兩個請求同時來也一樣。
//! What the company directory (SCIM) changes leaves a line in the audit log: which provider, to whom, and what changed. Sending
//! the same thing again every few minutes is how a directory works; it changes nothing, so there is no line. The site always
//! keeps an administrator, also when two requests come at the same moment.
use crate::common;

use std::time::Duration;

use axum::http::{Method, StatusCode};
use serde_json::{json, Value};

use common::{line, lines_of, scim, wait, Resp, TestApp};
use telepy_server::db;

/// 一個會推帳號和群組過來的提供者「Corp」。/ A provider, "Corp", that pushes accounts and groups.
struct Directory {
    app: TestApp,
    /// 管理員 nat 的登入。/ The sign-in of nat, the administrator.
    nat: String,
    provider: i64,
    token: String,
}

/// 推一次：請求、要回的狀態，和日誌該多的那幾行（種類, 「誰」後面的話）。/ One push: the request, the status it is answered with, and the lines the log gains: (kind, what follows the "who").
type Step = (Method, &'static str, Value, StatusCode, Vec<(&'static str, &'static str)>);

impl Directory {
    /// 推來的群組會變成 `groups_as`（role / group）。/ Groups it pushes become `groups_as` (role / group).
    async fn start(groups_as: &str) -> Directory {
        let app = common::spawn().await;
        let nat = app.login("nat", "pw").await;
        let corp = json!({"name": "Corp", "issuer": "https://idp.example", "client_id": "telepy", "scim_groups_as": groups_as});
        let provider = app.post("/api/site/oidc", Some(&nat), corp).await.json["created_id"].as_i64().unwrap();
        let token = app.post(&format!("/api/site/oidc/{provider}/scim-token"), Some(&nat), json!({})).await.json["token"].as_str().unwrap().to_string();
        Directory { app, nat, provider, token }
    }

    /// 送一個請求；裡面的 `{ann}`、`{Ops}` 換成那個帳號、角色或群組的編號。/ Sends a request; `{ann}` or `{Ops}` in it stands for the number of that account, role or group.
    async fn push(&self, method: Method, path: &str, body: Value) -> Resp {
        let known: Vec<(i64, String)> = sqlx::query_as("SELECT id, username FROM auth_user UNION ALL SELECT id, COALESCE(display_name, name) FROM telepy_user_group WHERE owner_id IS NULL")
            .fetch_all(&self.app.state.db.read)
            .await
            .unwrap();
        let numbered = |text: String| known.iter().fold(text, |text, (id, name)| text.replace(&format!("{{{name}}}"), &id.to_string()));
        let body = (!body.is_null()).then(|| serde_json::from_str(&numbered(body.to_string())).unwrap());
        scim(&self.app, method, &numbered(path.to_string()), &self.token, body).await
    }

    /// 一步一步推，每一步寫下的要正好是那幾行。/ Pushes step by step; each must leave exactly those lines.
    async fn walk(&self, steps: Vec<Step>) {
        for (n, (method, path, body, status, want)) in steps.into_iter().enumerate() {
            let what = format!("step {}: {method} {path} {body}", n + 1);
            let (r, lines) = lines_of(&self.app, self.push(method, path, body)).await;
            assert_eq!(r.status, status, "{what}: {}", r.text);
            let want: Vec<(String, String)> = want.into_iter().map(|(kind, text)| (kind.into(), format!("company directory sync (\"Corp\") {text}"))).collect();
            assert_eq!(lines, want, "{what}");
        }
    }

    async fn sql(&self, sql: &str) {
        sqlx::query(sql).execute(&self.app.state.db.write).await.unwrap();
    }

    /// 還登入得了的管理員。/ The administrators who can still sign in.
    async fn administrators(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT username FROM auth_user WHERE is_superuser = 1 AND is_active = 1 ORDER BY username").fetch_all(&self.app.state.db.read).await.unwrap()
    }
}

fn person(name: &str, more: Value) -> Value {
    let mut all = json!({"userName": format!("{name}@corp.example"), "active": true});
    all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    all
}

fn active(on: impl Into<Value>) -> Value {
    json!({"Operations": [{"op": "replace", "path": "active", "value": on.into()}]})
}

/// 帳號：建、改、停用、啟用、不管了、再接回來。/ Accounts: made, changed, switched off and on, let go, taken back.
#[tokio::test]
async fn what_it_does_to_an_account_is_told_once() {
    use StatusCode as S;
    let dir = Directory::start("role").await;
    let ann = |more: Value| {
        let mut all = person("ann", json!({"name": {"givenName": "Ann", "familyName": "Lee"}}));
        all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        all
    };
    let moved = json!([{"value": "ann@new.example", "primary": true}]);
    let at = "/Users/{ann}";
    dir.walk(vec![
        (Method::POST, "/Users", ann(json!({})), S::CREATED, vec![("scim_user", "created the account ann")]),
        (Method::POST, "/Users", person("bob", json!({"active": false})), S::CREATED, vec![("scim_user", "created the account bob, disabled")]),
        // 一樣的再送幾次；`displayName` 和 `externalId` 只是替它記著，Telepy 自己不看。/ The same again; `displayName` and `externalId` are only kept for it, nothing in Telepy reads them.
        (Method::PUT, at, ann(json!({})), S::OK, vec![]),
        (Method::PUT, at, ann(json!({})), S::OK, vec![]),
        (Method::PUT, at, ann(json!({"displayName": "Ann L.", "externalId": "00u1"})), S::OK, vec![]),
        // 改了什麼就說什麼；一次改幾樣是一行。/ What changed is what it says; several at once are one line.
        (Method::PUT, at, ann(json!({"emails": moved})), S::OK, vec![("scim_user", "changed the account ann: email \"ann@corp.example\" → \"ann@new.example\"")]),
        (
            Method::PATCH,
            at,
            json!({"Operations": [{"op": "replace", "value": {"name.givenName": "Anna", "name.familyName": "Wu", "userName": "ann.wu@corp.example"}}]}),
            S::OK,
            vec![("scim_user", "changed the account ann: first name \"Ann\" → \"Anna\"; last name \"Lee\" → \"Wu\"; userName \"ann@corp.example\" → \"ann.wu@corp.example\"")],
        ),
        (Method::PATCH, at, active(false), S::OK, vec![("user_disabled", "disabled ann")]),
        (Method::PATCH, at, active("False"), S::OK, vec![]),
        (
            Method::PATCH,
            at,
            json!({"Operations": [{"op": "remove", "path": "emails"}, {"op": "replace", "path": "active", "value": true}]}),
            S::OK,
            vec![("scim_user", "changed the account ann: email \"ann@new.example\" → none"), ("user_enabled", "enabled ann")],
        ),
        // DELETE：不再管這個帳號，帳號留著、停用。/ DELETE: it stops managing the account, which stays, switched off.
        (Method::DELETE, at, Value::Null, S::NO_CONTENT, vec![("user_disabled", "disabled ann"), ("scim_user", "stopped managing the account ann (it stays)")]),
        (Method::DELETE, at, Value::Null, S::NOT_FOUND, vec![]),
        (Method::PUT, at, ann(json!({"active": true})), S::NOT_FOUND, vec![]),
        (
            Method::POST,
            "/Users",
            ann(json!({"name": {"givenName": "Anna", "familyName": "Wu"}})),
            S::CREATED,
            vec![
                ("scim_user", "manages the account ann again"),
                ("scim_user", "changed the account ann: email none → \"ann@corp.example\"; userName \"ann.wu@corp.example\" → \"ann@corp.example\""),
                ("user_enabled", "enabled ann"),
            ],
        ),
        (Method::DELETE, "/Users/{bob}", Value::Null, S::NO_CONTENT, vec![("scim_user", "stopped managing the account bob (it stays)")]),
        (
            Method::POST,
            "/Users",
            person("bob", json!({"active": false, "name": {"familyName": "Ng"}})),
            S::CREATED,
            vec![("scim_user", "manages the account bob again"), ("scim_user", "changed the account bob: last name none → \"Ng\"")],
        ),
        // 不是它建的帳號，它碰不到。/ An account it did not make is out of its reach.
        (Method::POST, "/Users", person("nat", json!({})), S::CONFLICT, vec![]),
        (Method::DELETE, "/Users/{nat}", Value::Null, S::NOT_FOUND, vec![]),
    ])
    .await;
}

/// PATCH 只改它說的那幾樣，其他的照寫進去那一刻的樣子留著：它讀過之後，管理員停用了這個帳號，它改個姓不會又把人啟用。
/// A PATCH changes what it names and leaves the rest as it is at the moment of writing: an administrator switched the account off
/// after the directory had read it, and a new surname doesn't switch it on again.
#[tokio::test]
async fn a_patch_leaves_alone_what_it_does_not_name() {
    use StatusCode as S;
    let dir = Directory::start("role").await;
    let at = "/Users/{ann}";
    let surname = |name: &str| json!({"op": "replace", "path": "name.familyName", "value": name});
    dir.push(Method::POST, "/Users", person("ann", json!({"name": {"givenName": "Ann", "familyName": "Lee"}}))).await;
    // 管理員的改動剛好落在它讀和寫的中間。/ The administrator's change lands exactly between its reading and its writing.
    dir.sql("CREATE TRIGGER meanwhile BEFORE UPDATE ON telepy_scim_user BEGIN UPDATE auth_user SET is_active = 0, first_name = 'Annie' WHERE username = 'ann'; END").await;
    dir.walk(vec![(Method::PATCH, at, json!({"Operations": [surname("Wu")]}), S::OK, vec![("scim_user", "changed the account ann: last name \"Lee\" → \"Wu\"")])]).await;
    let ann = dir.push(Method::GET, at, Value::Null).await.json;
    assert_eq!((&ann["active"], &ann["name"]["givenName"]), (&json!(false), &json!("Annie")), "{ann}");
    // 說了要啟用，才啟用。/ Only when it says so is the account switched on.
    dir.sql("DROP TRIGGER meanwhile").await;
    let both = json!({"Operations": [{"op": "replace", "value": {"active": true, "name.familyName": "Lee"}}]});
    dir.walk(vec![(Method::PATCH, at, both, S::OK, vec![("scim_user", "changed the account ann: last name \"Wu\" → \"Lee\""), ("user_enabled", "enabled ann")])]).await;
}

/// 接回一個帳號和換上它的新資料是同一件事，做不成就都沒做。否則舊的地址有一段時間又找得到這個帳號，單一登入會把現在用那個地址的人連進來。
/// Taking an account back and putting in its new details is one thing: whole or not at all. Otherwise the old address finds the
/// account again for a while, and single sign-on links it to whoever has that address now.
#[tokio::test]
async fn an_account_is_taken_back_whole_or_not_at_all() {
    use StatusCode as S;
    let dir = Directory::start("role").await;
    dir.push(Method::POST, "/Users", person("ann", json!({}))).await;
    dir.push(Method::DELETE, "/Users/{ann}", Value::Null).await;
    let back = person("ann", json!({"emails": [{"value": "ann@new.example"}]}));
    dir.sql("CREATE TRIGGER broken BEFORE UPDATE OF email ON auth_user BEGIN SELECT RAISE(ABORT, 'broken'); END").await;
    dir.walk(vec![(Method::POST, "/Users", back.clone(), S::INTERNAL_SERVER_ERROR, vec![])]).await;
    assert_eq!(db::scim::provisioned_for(&dir.app.state.db, dir.provider, Some("ann@corp.example"), None).await.unwrap(), None, "the old address leads nowhere");
    dir.sql("DROP TRIGGER broken").await;
    let done = vec![("scim_user", "manages the account ann again"), ("scim_user", "changed the account ann: email \"ann@corp.example\" → \"ann@new.example\""), ("user_enabled", "enabled ann")];
    dir.walk(vec![(Method::POST, "/Users", back.clone(), S::CREATED, done), (Method::POST, "/Users", back, S::CONFLICT, vec![])]).await;
}

/// 它建的帳號、角色、群組從第一刻起就是它的。「是它的」那一筆寫不成，就什麼都沒建，它再送一次照樣建得起來：建了卻不是它的話，
/// 它之後每次再送都是 409，永遠認不回來。
/// The accounts, roles and groups it makes are its own from their first moment. When the row that says so can't be written, nothing
/// was made, and sending it again makes it: made and not its own, it would hear 409 every time from then on, for ever.
#[tokio::test]
async fn what_it_makes_is_its_own_or_is_not_made() {
    use StatusCode as S;
    for (groups_as, its_own, path, body, made, told) in [
        ("role", "telepy_scim_user", "/Users", person("ann", json!({})), "auth_user WHERE username = 'ann'", ("scim_user", "created the account ann")),
        ("role", "telepy_scim_group", "/Groups", json!({"displayName": "Ops"}), "telepy_user_group WHERE name = 'Ops'", ("scim_group", "created the role \"Ops\"")),
        ("group", "telepy_scim_group", "/Groups", json!({"displayName": "Crew"}), "telepy_user_group WHERE display_name = 'Crew'", ("share_group", "created the group \"Crew\"")),
    ] {
        let dir = Directory::start(groups_as).await;
        dir.sql(&format!("CREATE TRIGGER broken BEFORE INSERT ON {its_own} BEGIN SELECT RAISE(ABORT, 'broken'); END")).await;
        dir.walk(vec![(Method::POST, path, body.clone(), S::INTERNAL_SERVER_ERROR, vec![])]).await;
        let there: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {made}")).fetch_one(&dir.app.state.db.read).await.unwrap();
        assert_eq!(there, 0, "{path} as a {groups_as}: made, and not its own");
        dir.sql("DROP TRIGGER broken").await;
        dir.walk(vec![(Method::POST, path, body, S::CREATED, vec![told])]).await;
    }
}

/// 最後一位管理員不會被停用；它每隔幾分鐘就再要求一次，所以只說第一次。照做了、或它不再要求了，下一次又是第一次。
/// The last administrator is never switched off. The directory asks again every few minutes, so only the first time is told;
/// once it was done, or it stopped asking, the next time is a first one again.
#[tokio::test]
async fn the_last_administrator_stays_and_that_is_told_once() {
    use StatusCode as S;
    let dir = Directory::start("role").await;
    let at = "/Users/{ann}";
    let stays = || vec![("scim_user", "asked to disable ann, the last administrator: the account stays on")];
    dir.walk(vec![(Method::POST, "/Users", person("ann", json!({})), S::CREATED, vec![("scim_user", "created the account ann")])]).await;
    dir.sql("UPDATE auth_user SET is_superuser = (username = 'ann')").await;
    dir.walk(vec![
        (Method::PATCH, at, active(false), S::OK, stays()),
        (Method::PATCH, at, active(false), S::OK, vec![]),
        (Method::PUT, at, person("ann", json!({"active": false})), S::OK, vec![]),
        // 它改口了，然後又要求一次。/ It thinks better of it, then asks once more.
        (Method::PATCH, at, active(true), S::OK, vec![]),
        (Method::PATCH, at, active(false), S::OK, stays()),
    ])
    .await;
    assert_eq!(dir.push(Method::GET, at, Value::Null).await.json["active"], true, "the directory is told that the account is on");
    assert_eq!(dir.administrators().await, ["ann"]);

    // 有了別的管理員，同樣的要求就照做。/ With another administrator the same request is carried out.
    dir.sql("UPDATE auth_user SET is_superuser = 1 WHERE username = 'nat'").await;
    dir.walk(vec![(Method::PATCH, at, active(false), S::OK, vec![("user_disabled", "disabled ann")]), (Method::PATCH, at, active(true), S::OK, vec![("user_enabled", "enabled ann")])]).await;
    dir.sql("UPDATE auth_user SET is_superuser = 0 WHERE username = 'nat'").await;
    let mut gone = stays();
    gone.push(("scim_user", "stopped managing the account ann (it stays)"));
    dir.walk(vec![(Method::DELETE, at, Value::Null, S::NO_CONTENT, gone)]).await;
    assert_eq!(dir.administrators().await, ["ann"]);
}

/// 剩下的兩位管理員同時被停用：留下一位，日誌說得出是哪一位。
/// Both remaining administrators are switched off at the same moment: one stays, and the log says which.
#[tokio::test]
async fn two_administrators_switched_off_at_once_leave_one() {
    let dir = Directory::start("role").await;
    for name in ["ann", "bob"] {
        assert_eq!(dir.push(Method::POST, "/Users", person(name, json!({}))).await.status, StatusCode::CREATED);
    }
    for round in 1..=10 {
        dir.sql("UPDATE auth_user SET is_active = 1, is_superuser = (username <> 'nat')").await;
        for name in ["ann", "bob"] {
            // 上一輪拒絕過的，這一輪又是第一次。/ What was refused in the last round is a first time in this one.
            dir.push(Method::PATCH, &format!("/Users/{{{name}}}"), active(true)).await;
        }
        let both = async { tokio::join!(dir.push(Method::PATCH, "/Users/{ann}", active(false)), dir.push(Method::PATCH, "/Users/{bob}", active(false))) };
        let ((ann, bob), mut lines) = lines_of(&dir.app, both).await;
        assert_eq!((ann.status, bob.status), (StatusCode::OK, StatusCode::OK), "round {round}");
        let left = dir.administrators().await;
        assert_eq!(left.len(), 1, "round {round}: administrators left: {left:?}");
        let (stays, goes) = if left[0] == "ann" { ("ann", "bob") } else { ("bob", "ann") };
        let by = "company directory sync (\"Corp\")";
        lines.sort();
        assert_eq!(
            lines,
            [
                ("scim_user".to_string(), format!("{by} asked to disable {stays}, the last administrator: the account stays on")),
                ("user_disabled".to_string(), format!("{by} disabled {goes}"))
            ],
            "round {round}"
        );
    }
}

/// 兩個請求重疊，後到的說了算：先要求啟用 ann，接著就不管她了，最後她是停用的。擠在一起的話，後一個看到她本來就停用著，放掉就走；前一個還在排隊，
/// 輪到它時又把她打開，那時已經沒有誰在管她了。
/// Two requests overlap, and the later one has the last word: asked to switch ann on and then to let her go, she ends up off. Mixed up, the
/// later one finds her off as it is and just lets her go; the earlier one is still waiting, and then switches on an account nobody manages.
#[tokio::test]
async fn the_later_of_two_requests_has_the_last_word() {
    let dir = Directory::start("role").await;
    dir.push(Method::POST, "/Users", person("ann", json!({"active": false}))).await;
    let ann = async || db::users::by_username(&dir.app.state.db, "ann").await.unwrap().unwrap();
    let turn = dir.app.state.access.hold().await;
    let later = async {
        // 前一個已經改了她的名字，等著啟用她。/ The earlier one has changed her name, and waits to switch her on.
        wait::until_async("the earlier request to change her name", wait::LIMIT, async || ann().await.first_name == "Anna").await;
        let once_it_waits = async {
            wait::until("the later request to wait for its turn", wait::LIMIT, || dir.app.state.directory.waiting() == 1).await;
            drop(turn);
        };
        tokio::join!(dir.push(Method::DELETE, "/Users/{ann}", Value::Null), once_it_waits).0
    };
    let on = json!({"Operations": [{"op": "replace", "value": {"name.givenName": "Anna", "active": true}}]});
    let (earlier, later) = tokio::join!(dir.push(Method::PATCH, "/Users/{ann}", on), later);
    assert_eq!((later.status, ann().await.is_active), (StatusCode::NO_CONTENT, false), "the earlier one: {} {}", earlier.status, earlier.text);
    assert_eq!(earlier.status, StatusCode::OK, "{}", earlier.text);
}

/// 兩位管理員在網頁上同時停用對方、或拿掉對方的管理員身分：一個做成了，另一個被擋下來，網站還有一位管理員。
/// Two administrators switch each other off on the web at the same moment, or take the role from each other: one succeeds, the
/// other is refused, and the site still has an administrator.
#[tokio::test]
async fn two_administrators_removing_each_other_leave_one() {
    let dir = Directory::start("role").await;
    dir.app.create_user("eve", "pw").await;
    let id = async |name: &str| db::users::by_username(&dir.app.state.db, name).await.unwrap().unwrap().id;
    let (nat, eve) = (id("nat").await, id("eve").await);
    let (off, no_role) = (json!({"is_active": false}), json!({"is_superuser": false}));
    for (to_eve, to_nat) in [(&off, &off), (&no_role, &no_role), (&off, &no_role), (&no_role, &off)] {
        // 兩個都只是拿掉身分的話，除了寫入那一句，沒有別的擋得下來：一定要看到它擋過。
        // When both only take the role, nothing but the write itself can refuse: it has to be seen doing so.
        let only_the_write = [to_eve, to_nat] == [&no_role, &no_role];
        let (mut round, mut as_the_last_one) = (0, 0);
        while round < 3 || (only_the_write && as_the_last_one == 0) {
            round += 1;
            assert!(round <= 50, "the write itself never had to refuse");
            dir.sql("UPDATE auth_user SET is_active = 1, is_superuser = 1").await;
            let sign_in = async |who: i64| dir.app.signed_in(who, "password").await["access_token"].as_str().unwrap().to_string();
            let (by_nat, by_eve) = (sign_in(nat).await, sign_in(eve).await);
            let (at_eve, at_nat) = (format!("/api/user/users/{eve}"), format!("/api/user/users/{nat}"));
            // 誰都還不能寫：等兩個請求都確認過自己是管理員了，才放它們去寫。/ Neither can write yet: both have been let in as administrators by the time they may.
            let writer = dir.app.state.db.write.acquire().await.unwrap();
            let let_them_write = async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                drop(writer);
            };
            let (a, b, ()) = tokio::join!(dir.app.post(&at_eve, Some(&by_nat), to_eve.clone()), dir.app.post(&at_nat, Some(&by_eve), to_nat.clone()), let_them_write);
            let what = format!("nat: {to_eve}, eve: {to_nat}, round {round}: {} {} / {} {}", a.status, a.text, b.status, b.text);
            assert_eq!(dir.administrators().await.len(), 1, "{what}");
            let lost = match (a.status.is_success(), b.status.is_success()) {
                (true, false) => b,
                (false, true) => a,
                _ => panic!("one of them wins: {what}"),
            };
            match lost.status {
                StatusCode::CONFLICT => {
                    assert_eq!(lost.json["code"], "last_admin", "{what}");
                    as_the_last_one += 1;
                }
                // 輪到它的時候，這個人自己已經不是管理員、或已經登出了。/ By its turn this person was no administrator any more, or signed out.
                StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED => {}
                _ => panic!("{what}"),
            }
        }
    }
}

/// 一個請求改兩樣，其中一樣會被擋下來的話，就什麼都沒改。bob 一成為能登入的管理員，nat 自己的身分就在同一刻被拿掉（像剛好有一次單一登入）：
/// 先給 bob 管理員、再停用他的話，第二步會被擋，第一步卻已經做了。
/// A request that changes two things, one of which is refused, changed neither. The moment bob is an administrator who can sign in, nat's
/// own role goes (as by a sign-in right then): were bob made an administrator first and switched off next, the second step would be refused
/// with the first one done.
#[tokio::test]
async fn a_refused_request_did_nothing_of_it() {
    let dir = Directory::start("role").await;
    dir.app.create_user("bob", "pw").await;
    let bob = async || db::users::by_username(&dir.app.state.db, "bob").await.unwrap().unwrap();
    let at = format!("/api/user/users/{}", bob().await.id);
    dir.sql("CREATE TRIGGER meanwhile AFTER UPDATE OF is_superuser, is_active ON auth_user WHEN NEW.username = 'bob' AND NEW.is_superuser AND NEW.is_active BEGIN UPDATE auth_user SET is_superuser = 0 WHERE username = 'nat'; END").await;
    let mut wrong = Vec::new();
    for (was_admin, was_on) in [(false, true), (false, false), (true, false)] {
        for (admin, on) in [(true, false), (false, false), (false, true), (true, true)] {
            dir.sql(&format!("UPDATE auth_user SET is_superuser = {was_admin}, is_active = {was_on} WHERE username = 'bob'")).await;
            dir.sql("UPDATE auth_user SET is_superuser = 1 WHERE username = 'nat'").await;
            let r = dir.app.post(&at, Some(&dir.nat), json!({"is_superuser": admin, "is_active": on})).await;
            let is = bob().await;
            let want = if r.status.is_success() { (admin, on) } else { (was_admin, was_on) };
            if (is.is_superuser, is.is_active) != want || dir.administrators().await.is_empty() {
                wrong.push(format!("administrator {was_admin} → {admin}, on {was_on} → {on}: {} {}, but bob is {:?}", r.status, r.text, (is.is_superuser, is.is_active)));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 角色：建、改名、進出、刪除，一個請求一行。/ Roles: made, renamed, joined and left, deleted; a line for each request.
#[tokio::test]
async fn what_it_does_to_a_role_is_told_once() {
    use StatusCode as S;
    let dir = Directory::start("role").await;
    for name in ["ann", "bob"] {
        dir.push(Method::POST, "/Users", person(name, json!({}))).await;
    }
    let ops = |name: &str, members: &[&str]| json!({"displayName": name, "members": members.iter().map(|m| json!({"value": format!("{{{m}}}")})).collect::<Vec<_>>()});
    let edit = |op: &str, who: &str| json!({"Operations": [{"op": op, "path": "members", "value": [{"value": format!("{{{who}}}")}]}]});
    dir.walk(vec![
        // nat 不歸它管，所以進不去。/ nat isn't an account it manages, and doesn't get in.
        (Method::POST, "/Groups", ops("Ops", &["ann", "bob", "nat"]), S::CREATED, vec![("scim_group", "created the role \"Ops\" with ann, bob")]),
        (Method::POST, "/Groups", ops("Empty", &[]), S::CREATED, vec![("scim_group", "created the role \"Empty\"")]),
        (Method::PUT, "/Groups/{Ops}", ops("Ops", &["bob", "ann"]), S::OK, vec![]),
        (Method::PATCH, "/Groups/{Ops}", edit("add", "ann"), S::OK, vec![]),
        (Method::PATCH, "/Groups/{Ops}", edit("remove", "ann"), S::OK, vec![("scim_group", "changed the role \"Ops\": removed ann")]),
        (Method::PATCH, "/Groups/{Ops}", json!({"Operations": [{"op": "replace", "value": {"externalId": "g1"}}]}), S::OK, vec![]),
        // 改名和進出在同一個請求裡，是同一行。/ Renamed and with other members in one request: one line.
        (Method::PUT, "/Groups/{Ops}", ops("Operations", &["ann"]), S::OK, vec![("scim_group", "changed the role \"Ops\": renamed it to \"Operations\"; added ann; removed bob")]),
        (Method::POST, "/Groups", ops("operations", &[]), S::CONFLICT, vec![]),
        (Method::DELETE, "/Groups/{Operations}", Value::Null, S::NO_CONTENT, vec![("scim_group", "deleted the role \"Operations\"")]),
    ])
    .await;
}

/// 群組（用來分享通道的）：說的話跟網頁上改的一樣，種類也一樣。/ Groups (to share tunnels with): the words and the kind are those of a change made on the web.
#[tokio::test]
async fn what_it_does_to_a_group_is_told_once() {
    use StatusCode as S;
    let dir = Directory::start("group").await;
    for name in ["ann", "bob"] {
        dir.push(Method::POST, "/Users", person(name, json!({}))).await;
    }
    let crew = |name: &str, members: &[&str]| json!({"displayName": name, "members": members.iter().map(|m| json!({"value": format!("{{{m}}}")})).collect::<Vec<_>>()});
    dir.walk(vec![
        (Method::POST, "/Groups", crew("Crew", &["ann", "nat"]), S::CREATED, vec![("share_group", "created the group \"Crew\" with ann")]),
        (Method::PUT, "/Groups/{Crew}", crew("Crew", &["ann"]), S::OK, vec![]),
        (Method::PUT, "/Groups/{Crew}", crew("Crew", &["bob"]), S::OK, vec![("share_group", "changed the group \"Crew\": added bob; removed ann")]),
        (Method::PUT, "/Groups/{Crew}", crew("Night", &["bob"]), S::OK, vec![("share_group", "changed the group \"Crew\": renamed it to \"Night\"")]),
        (Method::DELETE, "/Groups/{Night}", Value::Null, S::NO_CONTENT, vec![("share_group", "deleted the group \"Night\" (0 tunnel shares ended)")]),
    ])
    .await;
}

/// 提供者被刪掉：它的帳號連結跟著走，它管過的帳號、角色和群組留著。說得出各有幾個。
/// The provider is deleted: its account links go with it, the accounts, roles and groups it managed stay. The line tells how many of each.
#[tokio::test]
async fn a_deleted_provider_tells_what_it_managed() {
    let dir = Directory::start("role").await;
    for name in ["ann", "bob"] {
        dir.push(Method::POST, "/Users", person(name, json!({}))).await;
    }
    dir.push(Method::POST, "/Groups", json!({"displayName": "Ops"})).await;
    let site = format!("/api/site/oidc/{}", dir.provider);
    dir.app.patch(&site, Some(&dir.nat), json!({"scim_groups_as": "group"})).await;
    for name in ["Crew", "Night"] {
        dir.push(Method::POST, "/Groups", json!({"displayName": name})).await;
    }
    let ann = db::users::by_username(&dir.app.state.db, "ann").await.unwrap().unwrap().id;
    db::oidc::link(&dir.app.state.db, dir.provider, ann, "00u1").await.unwrap();
    // 有密碼：少了這個提供者，ann 還登入得了，才刪得掉。/ With a password ann can still sign in without the provider, so it may be deleted.
    dir.sql("UPDATE auth_user SET password = (SELECT password FROM auth_user WHERE username = 'nat') WHERE username = 'ann'").await;
    // 它不再管 bob 了，就不算。/ It stopped managing bob, who doesn't count.
    dir.push(Method::DELETE, "/Users/{bob}", Value::Null).await;
    let (r, lines) = lines_of(&dir.app, dir.app.delete(&site, Some(&dir.nat))).await;
    assert!(r.status.is_success(), "{}", r.text);
    assert_eq!(lines, line("sso_provider", "nat removed the sign-in provider \"Corp\" and 1 account link; it managed 1 account, 1 role and 2 groups, which stay"));
    let left: i64 = sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM telepy_scim_user) + (SELECT COUNT(*) FROM telepy_scim_group) + (SELECT COUNT(*) FROM social_account)").fetch_one(&dir.app.state.db.read).await.unwrap();
    assert_eq!(left, 0);
}

/// 指向一個角色或群組的單一登入規則跟著它走，網頁上刪的、同步刪的都說一聲。
/// The sign-in rules pointing at a role or a group go with it, and that is told, whether it was deleted on the web or by the sync.
#[tokio::test]
async fn the_sign_in_rules_that_go_with_it_are_told() {
    let dir = Directory::start("role").await;
    let web = async |method, path: &str, body: Value| dir.app.request(method, path, Some(&dir.nat), Some(body)).await;
    let made = |r: Resp| r.json["created_id"].as_i64().unwrap();
    let site = format!("/api/site/oidc/{}", dir.provider);
    let mut wrong = Vec::new();
    for (noun, kind, api, by_sync) in [
        ("role", "user_group", "/api/access/groups", false),
        ("group", "share_group", "/api/access/share-groups", false),
        ("role", "scim_group", "", true),
        ("group", "share_group", "", true),
    ] {
        let id = if by_sync {
            web(Method::PATCH, &site, json!({"scim_groups_as": noun})).await;
            dir.push(Method::POST, "/Groups", json!({"displayName": "Ops"})).await.json["id"].as_str().unwrap().parse().unwrap()
        } else {
            made(web(Method::POST, api, json!({"name": "Ops"})).await)
        };
        let rules: Vec<Value> = ["ops", "sre"].iter().map(|from| json!({"idp_group": from, "target": "group", "group_id": id})).collect();
        assert_eq!(web(Method::PATCH, &site, json!({"group_rules": rules})).await.status, StatusCode::OK);
        let delete = async {
            if by_sync { dir.push(Method::DELETE, &format!("/Groups/{id}"), Value::Null).await } else { web(Method::DELETE, &format!("{api}/{id}"), json!({})).await }
        };
        let (r, lines) = lines_of(&dir.app, delete).await;
        assert!(r.status.is_success(), "{}", r.text);
        let who = if by_sync { "company directory sync (\"Corp\")" } else { "nat" };
        let shares = if noun == "group" { " (0 tunnel shares ended)" } else { "" };
        let want = [(kind.to_string(), format!("{who} deleted the {noun} \"Ops\"{shares}")), (kind.to_string(), format!("2 sign-in rules for the {noun} \"Ops\" ended: {who} deleted the {noun}"))];
        if lines != want {
            wrong.push(format!("{noun}, by the sync: {by_sync}\n  want {want:?}\n  got  {lines:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 別人搶先刪掉了：這個請求什麼都沒刪，日誌就沒有它的那一行，跟著走的規則也不算在它頭上。
/// Somebody else deleted it first: this request deleted nothing, so there is no line of its own, and the rules that go with it are not
/// put down to it either.
#[tokio::test]
async fn only_who_deleted_it_answers_for_what_went_with_it() {
    let dir = Directory::start("role").await;
    let ann = dir.push(Method::POST, "/Users", person("ann", json!({}))).await.json["id"].clone();
    let site = format!("/api/site/oidc/{}", dir.provider);
    let mut wrong = Vec::new();
    for by_sync in [false, true] {
        let id = dir.push(Method::POST, "/Groups", json!({"displayName": "Ops", "members": [{"value": ann}]})).await.json["id"].as_str().unwrap().to_string();
        let rule = json!([{"idp_group": "ops", "target": "group", "group_id": id.parse::<i64>().unwrap()}]);
        assert_eq!(dir.app.patch(&site, Some(&dir.nat), json!({"group_rules": rule})).await.status, StatusCode::OK);
        let (r, lines) = if by_sync {
            // 角色在它動手的那一刻已經沒了。/ The role is gone the moment it sets about it.
            dir.sql("CREATE TRIGGER meanwhile BEFORE DELETE ON telepy_user_group_member BEGIN DELETE FROM telepy_user_group WHERE name = 'Ops'; END").await;
            let path = format!("/Groups/{id}");
            let told = lines_of(&dir.app, dir.push(Method::DELETE, &path, Value::Null)).await;
            dir.sql("DROP TRIGGER meanwhile").await;
            told
        } else {
            // 管理員的刪除是一個寫入，裡面沒有別人插得進來：別人搶先 = 輪到它寫的時候角色已經不在了。
            // An administrator's delete is one write, with no room for anybody inside it: somebody else being faster = the role is gone when its turn to write comes.
            let mut writer = dir.app.state.db.write.acquire().await.unwrap();
            let gone_first = async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                for gone in ["DELETE FROM telepy_user_group_member WHERE group_id = ?", "DELETE FROM telepy_user_group WHERE id = ?"] {
                    sqlx::query(gone).bind(id.parse::<i64>().unwrap()).execute(&mut *writer).await.unwrap();
                }
                drop(writer);
            };
            let path = format!("/api/access/groups/{id}");
            let ((r, ()), lines) = lines_of(&dir.app, async { tokio::join!(dir.app.delete(&path, Some(&dir.nat)), gone_first) }).await;
            (r, lines)
        };
        if (r.status, lines.len()) != (StatusCode::NOT_FOUND, 0) {
            wrong.push(format!("by the sync: {by_sync}: {} {lines:?}", r.status));
        }
        db::oidc::forget_group(&dir.app.state.db, id.parse().unwrap()).await.unwrap();
    }
    // 群組也一樣：輪到它的時候群組已經不在了，那是 404，不是伺服器的錯。/ The same for a group: gone by its turn is a 404, not the server's fault.
    dir.app.patch(&site, Some(&dir.nat), json!({"scim_groups_as": "group"})).await;
    dir.push(Method::POST, "/Groups", json!({"displayName": "Crew"})).await;
    let turn = dir.app.state.access.hold().await;
    let gone_first = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        dir.sql("DELETE FROM telepy_user_group WHERE display_name = 'Crew'").await;
        drop(turn);
    };
    let ((r, ()), lines) = lines_of(&dir.app, async { tokio::join!(dir.push(Method::DELETE, "/Groups/{Crew}", Value::Null), gone_first) }).await;
    if (r.status, lines.len()) != (StatusCode::NOT_FOUND, 0) {
        wrong.push(format!("the group: {} {lines:?}", r.status));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 改名和換成員也一樣：改的時候角色或群組已經被刪掉了，就沒有改到什麼，也就沒有那一行。
/// Renaming it or changing who is in it, the same: the role or the group was deleted before the change got written, so nothing was
/// changed, and there is no line.
#[tokio::test]
async fn what_is_gone_was_not_changed() {
    let dir = Directory::start("role").await;
    dir.app.create_user("ann", "pw").await;
    let ann = db::users::by_username(&dir.app.state.db, "ann").await.unwrap().unwrap().id;
    let mut wrong = Vec::new();
    for (method, area, below, change) in [
        (Method::PATCH, "/api/access/groups", "", json!({"name": "Renamed"})),
        (Method::PATCH, "/api/access/groups", "", json!({"members": [ann]})),
        (Method::POST, "/api/access/groups", "/members", json!({"add": [ann]})),
        (Method::PATCH, "/api/access/share-groups", "", json!({"name": "Renamed"})),
        (Method::PATCH, "/api/access/share-groups", "", json!({"description": "New"})),
    ] {
        let id = dir.app.post(area, Some(&dir.nat), json!({"name": "Ops"})).await.json["created_id"].as_i64().unwrap();
        let mut writer = dir.app.state.db.write.acquire().await.unwrap();
        let gone_first = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            sqlx::query("DELETE FROM telepy_user_group WHERE id = ?").bind(id).execute(&mut *writer).await.unwrap();
            drop(writer);
        };
        let path = format!("{area}/{id}{below}");
        let ((r, ()), lines) = lines_of(&dir.app, async { tokio::join!(dir.app.request(method, &path, Some(&dir.nat), Some(change.clone())), gone_first) }).await;
        if (r.status, lines.len()) != (StatusCode::NOT_FOUND, 0) {
            wrong.push(format!("{path} {change}: {} {lines:?}", r.status));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
