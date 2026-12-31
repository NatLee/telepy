//! 改存取的每一條路都走同一個函式（`access_change::run`）：先算出誰從什麼變成什麼，過了規矩才寫，寫一行紀錄，再告訴大家。
//! Every way to change access goes through one function (`access_change::run`): work out who goes from what to what, write it
//! only once the rules are met, log it, then tell people.
use crate::common;

use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use common::lab::{free_port, sftp_server_bin, Hop, Lab, LabUser};
use common::{wait, Resp};
use serde_json::{json, Value};
use telepy_server::access_change::{self, Actor, Ask, Change, Done, Stopped, Unfit};
use telepy_server::permissions::Permission::{self, Admin, Edit, View};
use telepy_server::{db, permissions, step_up, util};

/// 一個請求：方法、路徑、內容。/ One request: method, path, body.
pub(crate) type Call = (Method, String, Value);

/// alice 的通道 nas（沒有真的裝置）、它的登入帳號，和幾個人。/ alice's tunnel nas (no device behind it), its login accounts, and some people.
pub(crate) struct Scene {
    pub(crate) lab: Lab,
    pub(crate) nas: i64,
    pub(crate) pi: i64,
    pub(crate) root: i64,
    pub(crate) alice: LabUser,
    pub(crate) bob: LabUser,
    pub(crate) carol: LabUser,
}

impl Scene {
    pub(crate) async fn start() -> Option<Scene> {
        let lab = Lab::start().await?;
        let (alice, bob, carol) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await);
        let nas = tunnel(&lab, &alice, "nas").await;
        let (pi, root) = (account(&lab, &alice, nas, "pi").await, account(&lab, &alice, nas, "root").await);
        Some(Scene { lab, nas, pi, root, alice, bob, carol })
    }

    /// 等到有這麼多個改動在排隊。/ Waits until this many changes are waiting for their turn.
    pub(crate) async fn in_line(&self, n: usize) {
        wait::until(&format!("{n} to wait for their turn"), wait::LIMIT, || self.lab.app.state.access.waiting() == n).await;
    }

    /// 在網頁上做這個改動。/ Makes this change, from the web.
    pub(crate) async fn change(&self, by: &LabUser, change: Change) -> Result<Done, Stopped> {
        access_change::run(&self.lab.app.state, Ask::new(web(by), vec![change])).await
    }

    pub(crate) fn share(&self, by: &LabUser, with: &LabUser, level: Permission, accounts: &[i64]) -> Change {
        Change::Share { tunnel: self.nas, person: with.id, by: by.id, level, accounts: accounts.iter().copied().collect(), expires_at: None }
    }

    pub(crate) fn end(&self, person: &LabUser) -> Change {
        Change::End { tunnel: self.nas, person: person.id }
    }

    pub(crate) fn share_with_group(&self, group: i64, level: Permission, accounts: &[i64]) -> Change {
        Change::GroupShare { tunnel: self.nas, group, by: self.alice.id, level, accounts: accounts.iter().copied().collect(), expires_at: None }
    }

    /// 之後在 nas 上要先確認是你。/ From now on nas asks people to confirm it's them.
    pub(crate) async fn ask_first(&self) {
        db::tunnels::set_require_step_up(&self.lab.app.state.db, self.nas, true).await.unwrap();
    }

    /// alice 的個人 API token，叫 ci，管理和分享都可以。/ alice's personal API token, called ci, that may manage and share.
    pub(crate) async fn ci(&self) -> String {
        let r = self.lab.app.post("/api/auth/tokens", Some(&self.alice.token), json!({ "name": "ci", "scopes": ["tunnels:manage", "tunnels:share"], "confirm": ["tunnels:share"], "expires_at": "never" })).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        r.json["secret"].as_str().unwrap().to_string()
    }

    /// 從路由送一個請求；`confirmed` = 這個人剛用兩步驟驗證確認過。/ Sends a request to a route; `confirmed` = this person has just confirmed it's them.
    pub(crate) async fn send(&self, token: &str, confirmed: Option<&LabUser>, (method, path, body): Call) -> Resp {
        let mut req = Request::builder().method(method).uri(path).header(header::AUTHORIZATION, format!("Bearer {token}")).header(header::CONTENT_TYPE, "application/json");
        if let Some(who) = confirmed {
            req = req.header(step_up::HEADER, self.lab.app.state.step_up.grant(who.id).0);
        }
        self.lab.app.send(req.body(Body::from(body.to_string())).unwrap()).await
    }

    /// 分享給一個人的四條路由，每一條都讓對方變多。/ The four routes about one person, each giving them more.
    pub(crate) fn gives(&self, to: &LabUser) -> [Call; 4] {
        let (nas, who) = (self.nas, to.id);
        [
            (Method::POST, format!("/tunnels/share/{nas}"), json!({ "shared_with_user_id": who, "permission_type": "view", "allowed_target_username_ids": [self.pi], "expires_at": "2099-01-01" })),
            (Method::PATCH, format!("/tunnels/update-permission/{nas}/{who}"), json!({ "permission_type": "edit" })),
            (Method::PATCH, format!("/tunnels/share/{nas}/{who}/allowed-usernames"), json!({ "allowed_target_username_ids": [self.pi, self.root] })),
            (Method::PATCH, format!("/tunnels/share/{nas}/{who}/expiry"), json!({ "expires_at": null })),
        ]
    }

    /// 把 [`Scene::gives`] 給的一樣一樣收回，最後是整筆。/ Takes back what [`Scene::gives`] gave, one by one, the share itself last.
    pub(crate) fn takes(&self, from: &LabUser) -> [Call; 4] {
        let (nas, who) = (self.nas, from.id);
        [
            (Method::PATCH, format!("/tunnels/share/{nas}/{who}/expiry"), json!({ "expires_at": "2099-01-01" })),
            (Method::PATCH, format!("/tunnels/share/{nas}/{who}/allowed-usernames"), json!({ "allowed_target_username_ids": [self.pi] })),
            (Method::PATCH, format!("/tunnels/update-permission/{nas}/{who}"), json!({ "permission_type": "view" })),
            self.unshare(from, ""),
        ]
    }

    pub(crate) fn unshare(&self, who: &LabUser, query: &str) -> Call {
        (Method::DELETE, format!("/tunnels/unshare/{}/{}{query}", self.nas, who.id), Value::Null)
    }

    /// nas 上的每一筆分享：誰、權限、期限、帳號。/ Every share of nas: who, permission, end, accounts.
    pub(crate) async fn shares(&self) -> Vec<String> {
        let accounts = "SELECT json_group_array(a.reverse_server_username_id) FROM tunnels_tunnelsharingallowedusername a WHERE a.tunnel_sharing_id = s.id";
        let sql = format!("SELECT json_array(s.shared_with_id, s.permission_type, s.expires_at, ({accounts})) FROM tunnels_tunnelsharing s WHERE s.tunnel_id = ? ORDER BY s.shared_with_id");
        sqlx::query_scalar(&sql).bind(self.nas).fetch_all(&self.lab.app.state.db.read).await.unwrap()
    }

    /// 管理員維護的群組。/ A group the admins keep.
    pub(crate) async fn group(&self, name: &str, members: &[&LabUser]) -> i64 {
        let members: Vec<i64> = members.iter().map(|m| m.id).collect();
        let r = self.lab.app.post("/api/access/share-groups", Some(&self.lab.admin_token), json!({ "name": name, "members": members })).await;
        assert!(r.status.is_success(), "{}", r.text);
        r.json["created_id"].as_i64().unwrap()
    }

    /// 某個人自己建的群組。/ A group someone made for themselves.
    pub(crate) async fn own_group(&self, maker: &LabUser, name: &str, members: &[&LabUser]) -> i64 {
        let r = self.lab.app.post("/api/user/groups", Some(&maker.token), json!({ "name": name, "members": members.iter().map(|m| m.id).collect::<Vec<_>>() })).await;
        assert!(r.status.is_success(), "{}", r.text);
        r.json["created_id"].as_i64().unwrap()
    }

    /// 這個人把自己的一把金鑰放上 nas。/ This person puts a key of theirs on nas.
    pub(crate) async fn lists_a_key(&self, who: &LabUser) {
        let key = self.lab.app.get("/api/reverse/user/keys", Some(&who.token)).await.json[0]["id"].clone();
        let r = self.lab.app.post(&format!("/api/reverse/server/{}/device-keys", self.nas), Some(&who.token), json!({ "user_key_ids": [key] })).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    }

    /// 在 nas 上申請更多；回申請的編號。/ Asks for more on nas; the request's id.
    pub(crate) async fn asks(&self, who: &LabUser, wants: Value) -> i64 {
        let r = self.lab.app.post(&format!("/api/reverse/server/{}/access-requests", self.nas), Some(&who.token), wants).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        r.json["id"].as_i64().unwrap()
    }

    /// 站台的管理員。/ The site's administrator.
    pub(crate) fn admin(&self) -> LabUser {
        LabUser { id: 1, username: "admin".into(), token: self.lab.admin_token.clone(), key: self.lab.keygen("admin") }
    }

    /// nas 分享給哪些群組的路由。/ The route for the groups nas is shared with.
    pub(crate) fn group_shares(&self) -> String {
        format!("/api/reverse/server/{}/group-shares", self.nas)
    }

    /// nas 分享給這個群組的那一筆。/ The share of nas with this group.
    pub(crate) async fn share_of(&self, group: i64) -> i64 {
        let shares = self.lab.app.get(&self.group_shares(), Some(&self.alice.token)).await;
        shares.json["shares"].as_array().unwrap().iter().find(|s| s["group_id"] == group).unwrap_or_else(|| panic!("{}", shares.text))["id"].as_i64().unwrap()
    }

    /// 送一個會改到 nas 的請求。`asks` = 還沒確認是本人的話先被擋下，而且什麼都沒變。
    /// Sends a request that changes who has nas. `asks` = refused first, with nothing changed, until they confirm it's them.
    pub(crate) async fn step(&self, who: &LabUser, call: Call, asks: bool) {
        let before = self.shares().await;
        if asks {
            let r = self.send(&who.token, None, call.clone()).await;
            assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("step_up_required")), "{call:?}: {}", r.text);
            assert_eq!(self.shares().await, before, "{call:?}: refused, so nothing changed");
        }
        let r = self.send(&who.token, asks.then_some(who), call.clone()).await;
        assert!(r.status.is_success(), "{call:?}: {}", r.text);
        assert_ne!(self.shares().await, before, "{call:?}");
    }

    /// 這個人在 nas 上那一筆的（編號、權限、是不是群組給的）。/ This person's row on nas: (id, permission, whether a group gives it).
    pub(crate) async fn row(&self, person: &LabUser) -> Option<(i64, String, bool)> {
        let row = db::sharing::get(&self.lab.app.state.db, self.nas, person.id).await.unwrap()?;
        Some((row.id, row.permission_type, row.group_share_id.is_some()))
    }

    /// nas 上這一種事件的每一行，舊的在前。/ Every line of these kinds on nas, oldest first.
    pub(crate) async fn log(&self, kinds: &[&str]) -> Vec<String> {
        let kinds = json!(kinds).to_string();
        sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE tunnel_id = ? AND event IN (SELECT value FROM json_each(?)) ORDER BY id").bind(self.nas).bind(kinds).fetch_all(&self.lab.app.state.db.read).await.unwrap()
    }

    /// 假裝時間到了：把這些欄位的期限改成過去。/ Pretends the time has come: puts these ends in the past.
    pub(crate) async fn ran_out(&self, table: &str, column: &str, person_or_share: i64) {
        let of = if table == "telepy_group_share" { "id = ?" } else { "tunnel_sharing_id IN (SELECT id FROM tunnels_tunnelsharing WHERE shared_with_id = ?)" };
        let of = if table == "tunnels_tunnelsharing" { "shared_with_id = ?" } else { of };
        let sql = format!("UPDATE {table} SET {column} = '2020-01-01 00:00:00.000000' WHERE {column} IS NOT NULL AND {of}");
        assert_ne!(sqlx::query(&sql).bind(person_or_share).execute(&self.lab.app.state.db.write).await.unwrap().rows_affected(), 0, "{table}.{column}");
    }

    pub(crate) fn inbox(&self, person: &LabUser) -> Inbox {
        Inbox(self.lab.app.state.hub.subscribe_user(person.id))
    }
}

/// 一個人收到的站內通知。/ The in-app notifications someone gets.
pub(crate) struct Inbox(tokio::sync::broadcast::Receiver<telepy_server::hub::Msg>);

impl Inbox {
    /// 到目前為止收到的。/ What has come in so far.
    pub(crate) fn all(&mut self) -> Vec<Value> {
        std::iter::from_fn(|| self.0.try_recv().ok()).map(|m| serde_json::from_str::<Value>(&m).unwrap()["message"].clone()).collect()
    }
}

/// 同一個請求，但只問會怎樣。/ The same request, only asking what it would do.
pub(crate) fn asking(call: &Call) -> Call {
    with(call, "dry_run=true")
}

/// 同一個請求，網址後面多加一樣。/ The same request with one more thing after its address.
pub(crate) fn with((method, path, body): &Call, query: &str) -> Call {
    (method.clone(), format!("{path}{}{query}", if path.contains('?') { "&" } else { "?" }), body.clone())
}

/// 核可（approve）或拒絕（deny）一個申請。/ Approves or denies a request.
pub(crate) fn decide(request: i64, answer: &str) -> Call {
    (Method::POST, format!("/api/reverse/access-requests/{request}/{answer}"), json!({}))
}

fn web(who: &LabUser) -> Actor {
    Actor::web(who.id, &who.username)
}

pub(crate) async fn tunnel(lab: &Lab, owner: &LabUser, name: &str) -> i64 {
    let key = lab.keygen(&format!("{name}-tunnel"));
    let new = db::tunnels::NewTunnel { user_id: owner.id, host_friendly_name: name, key: &key.public, reverse_port: free_port().into(), description: None };
    db::tunnels::create(&lab.app.state.db, new).await.unwrap().id
}

pub(crate) async fn account(lab: &Lab, owner: &LabUser, tunnel: i64, name: &str) -> i64 {
    let r = lab.app.post("/api/reverse/server/usernames", Some(&owner.token), json!({ "reverse_server": tunnel, "username": name })).await;
    assert!(r.status.is_success(), "{}", r.text);
    r.json["id"].as_i64().unwrap()
}

/// 幾秒之後，照資料庫的寫法。/ Some seconds from now, as the database writes it.
fn in_secs(secs: i64) -> String {
    util::db_time(chrono::Utc::now() + chrono::Duration::try_seconds(secs).unwrap())
}

#[tokio::test]
async fn a_manager_who_lost_the_tunnel_while_waiting_changes_nothing() {
    let Some(s) = Scene::start().await else { return };
    s.change(&s.alice, s.share(&s.alice, &s.bob, Admin, &[])).await.unwrap();
    let before = s.log(&["share"]).await;

    // bob 要分享給 carol，排在別人後面；等的時候他不再是「管理」了。/ bob shares with carol and waits their turn; meanwhile bob stops being ADMIN.
    let held = s.lab.app.state.access.hold().await;
    let ask = Ask::new(web(&s.bob), vec![s.share(&s.bob, &s.carol, View, &[s.pi])]);
    let waiting = tokio::spawn({
        let state = s.lab.app.state.clone();
        async move { access_change::run(&state, ask).await }
    });
    // 它在排隊了：如果是先讀再排，讀的就是舊的。/ It is in line by now: had it read before that, what it read is old.
    s.in_line(1).await;
    sqlx::query("UPDATE tunnels_tunnelsharing SET permission_type = 'view' WHERE shared_with_id = ?").bind(s.bob.id).execute(&s.lab.app.state.db.write).await.unwrap();
    drop(held);

    match wait::within("bob's turn", wait::LIMIT, waiting).await.unwrap() {
        Err(Stopped::Refused(e)) => assert_eq!((e.status, e.body), (StatusCode::FORBIDDEN, json!({ "error": "You do not have permission to manage sharing for this tunnel" }))),
        other => panic!("{other:?}"),
    }
    assert_eq!(s.row(&s.carol).await, None);
    assert_eq!(s.log(&["share"]).await, before, "nothing was done, so nothing is logged");
}

#[tokio::test]
async fn an_administrator_switched_off_while_waiting_changes_nothing() {
    let Some(s) = Scene::start().await else { return };
    let (admin, ops) = (s.admin(), s.group("ops", &[&s.bob]).await);
    let members = async || sqlx::query_scalar::<_, i64>("SELECT user_id FROM telepy_user_group_member WHERE group_id = ? ORDER BY user_id").bind(ops).fetch_all(&s.lab.app.state.db.read).await.unwrap();
    let add = |who: &LabUser| (Method::POST, format!("/api/access/share-groups/{ops}/members"), json!({ "add": [who.id] }));

    // 不在群組裡的管理員照樣改得了它。/ An administrator who is not in a group can still change it.
    let r = s.send(&admin.token, None, add(&s.carol)).await;
    assert!(r.status.is_success(), "{}", r.text);
    assert_eq!(members().await, [s.bob.id, s.carol.id]);

    // 排在別人後面，輪到的時候帳號已經停用。/ Queued behind someone else; by their turn the account is off.
    let held = s.lab.app.state.access.hold().await;
    let waiting = s.send(&admin.token, None, add(&s.alice));
    tokio::pin!(waiting);
    tokio::select! {
        r = &mut waiting => panic!("it is not its turn yet: {}", r.text),
        () = s.in_line(1) => {}
    }
    sqlx::query("UPDATE auth_user SET is_active = 0 WHERE id = ?").bind(admin.id).execute(&s.lab.app.state.db.write).await.unwrap();
    drop(held);
    let r = wait::within("the administrator's turn", wait::LIMIT, waiting).await;
    assert_eq!((r.status, &r.json), (StatusCode::UNAUTHORIZED, &json!({ "detail": "User is inactive", "code": "user_inactive" })), "as any request of theirs hears by now");
    assert_eq!(members().await, [s.bob.id, s.carol.id]);
}

/// 別人的一筆寫入，跟其他的一起排隊。/ A write of somebody else's, which waits in line with the others.
async fn writes(s: &Scene, sql: &str) {
    let mut tx = s.lab.app.state.db.begin_write().await.unwrap();
    let done = sqlx::query(sql).execute(&mut *tx).await.unwrap();
    assert_eq!(done.rows_affected(), 1, "{sql}");
    tx.commit().await.unwrap();
}

/// 兩個都在等著寫：第一個寫完，第二個才輪到。/ Both waiting to write: the second gets its turn once the first has written.
pub(crate) async fn one_after_the_other<A, B>(s: &Scene, first: impl std::future::Future<Output = A>, second: impl std::future::Future<Output = B>) -> (A, B) {
    let db = &s.lab.app.state.db;
    let writer = db.write.acquire().await.unwrap();
    let to_write = async |n: usize| wait::until(&format!("{n} to wait for the writer"), wait::LIMIT, || db.waiting_to_write() == n).await;
    let second = async {
        to_write(1).await;
        second.await
    };
    let let_go = async {
        to_write(2).await;
        drop(writer);
    };
    let (first, second, ()) = tokio::join!(first, second, let_go);
    (first, second)
}

/// 一個改動照它寫進去那一刻的樣子判斷：排在它前面寫好的都算，不管它自己是什麼時候送出的。
/// A change is judged by how things are the moment it is written: whatever was written ahead of it counts, whenever it was sent.
#[tokio::test]
async fn a_change_is_judged_by_how_things_are_when_it_is_written() {
    let Some(s) = Scene::start().await else { return };
    s.change(&s.alice, s.share(&s.alice, &s.carol, Admin, &[])).await.unwrap();

    // 看過清單之後 carol 又建了一把通道 token：收回分享會讓它失效，而這是沒看過的，所以要再看一次。
    // After the list was looked at carol made a tunnel token, which would end with the share. Nobody has seen that, so it is to be looked at again.
    let unshare = s.unshare(&s.carol, "");
    let seen = s.send(&s.alice.token, None, asking(&unshare)).await.json["seen"].as_str().unwrap().to_string();
    let as_seen = s.send(&s.alice.token, None, with(&unshare, &format!("seen={seen}")));
    let (_, r) = one_after_the_other(&s, s.tunnel_token(&s.carol, "late"), as_seen).await;
    assert_eq!((r.status, r.json["code"].as_str(), s.row(&s.carol).await.is_some()), (StatusCode::CONFLICT, Some("share_changed"), true), "{}", r.text);

    // 有人先加了一個叫 deploy 的登入帳號：改成同名就是重複，不是出錯。/ Somebody added a login account called deploy first: renaming another to it is a duplicate, not a failure.
    let rename = (Method::PATCH, format!("/api/reverse/server/usernames/{}", s.pi), json!({ "username": "deploy" }));
    let (_, r) = one_after_the_other(&s, account(&s.lab, &s.alice, s.nas, "deploy"), s.send(&s.alice.token, None, rename)).await;
    assert_eq!((r.status, &r.json), (StatusCode::BAD_REQUEST, &json!(["This tunnel already has a target user named 'deploy'."])), "{}", r.text);

    // 要留下的那把 token 剛好到期：沒有東西可以留，日誌也就不說留下了。/ The token to be kept has just run out: there is nothing to keep, and the log doesn't say that it was kept.
    let (lamp, _) = s.tunnel_token(&s.carol, "lamp").await;
    let runs_out = format!("UPDATE telepy_api_token SET expires_at = '2020-01-01 00:00:00.000000' WHERE id = {lamp}");
    let (_, r) = one_after_the_other(&s, writes(&s, &runs_out), s.send(&s.alice.token, None, s.unshare(&s.carol, &format!("?keep_machine_tokens={lamp}")))).await;
    let kept: Vec<String> = s.log(&["machine_token"]).await.into_iter().filter(|line| line.contains(" kept ")).collect();
    assert_eq!((r.status, s.row(&s.carol).await, kept), (StatusCode::OK, None, vec![]), "{}", r.text);

    // nas 剛改成要先確認是本人。/ nas has just begun to ask people to confirm it's them.
    let [give, ..] = s.gives(&s.bob);
    let asks_from_now_on = format!("UPDATE authorized_keys_reverseserverauthorizedkeys SET require_step_up = 1 WHERE id = {}", s.nas);
    let (_, r) = one_after_the_other(&s, writes(&s, &asks_from_now_on), s.send(&s.alice.token, None, give)).await;
    assert_eq!((r.status, r.json["code"].as_str(), s.row(&s.bob).await), (StatusCode::FORBIDDEN, Some("step_up_required"), None), "{}", r.text);
}

#[tokio::test]
async fn two_managers_at_once_leave_one_answer() {
    let Some(s) = Scene::start().await else { return };
    s.change(&s.alice, s.share(&s.alice, &s.bob, Admin, &[])).await.unwrap();
    for round in 0..20 {
        let (gives, takes) = (s.share(&s.alice, &s.carol, Edit, &[s.pi]), s.end(&s.carol));
        let (first, second) = if round % 2 == 0 { tokio::join!(s.change(&s.alice, gives), s.change(&s.bob, takes)) } else { tokio::join!(s.change(&s.bob, takes), s.change(&s.alice, gives)) };
        for done in [first, second] {
            assert!(!matches!(done, Err(Stopped::Failed(_) | Stopped::Refused(_))), "round {round}: {done:?}");
        }
        let has = s.row(&s.carol).await;
        let last = s.log(&["share"]).await.pop().unwrap();
        let says = if has.is_some() { "alice shared \"nas\" with carol: edit, accounts pi, no end" } else { "bob stopped sharing \"nas\" with carol" };
        assert_eq!(last, says, "round {round}: what the log says last is how it is");
        if has.is_some() {
            s.change(&s.alice, s.end(&s.carol)).await.unwrap();
        }
    }
}

#[tokio::test]
async fn a_change_is_finished_and_logged_even_when_the_caller_hangs_up() {
    let Some(s) = Scene::start().await else { return };
    let held = s.lab.app.state.access.hold().await;
    // 問了一次就走：排隊中的改動沒有人在等了。/ Asked once and gone: nobody waits for the queued change any more.
    tokio::select! {
        biased;
        done = s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[])) => panic!("it is not its turn yet: {done:?}"),
        () = std::future::ready(()) => {}
    }
    drop(held);
    wait::until_async("the line about bob", wait::LIMIT, async || s.log(&["share"]).await == ["alice shared \"nas\" with bob: view, no accounts, no end"]).await;
    assert!(s.row(&s.bob).await.is_some());
}

#[tokio::test]
async fn people_reached_through_a_group_are_told_and_logged() {
    let Some(s) = Scene::start().await else { return };
    let ops = s.group("ops", &[&s.bob, &s.carol]).await;
    // carol 有自己的設定：群組怎麼變都跟對方無關。/ carol has settings of their own: whatever the group gets does not reach them.
    s.change(&s.alice, s.share(&s.alice, &s.carol, View, &[])).await.unwrap();
    let skip = s.log(&["share"]).await.len();
    let (mut to_alice, mut to_bob, mut to_carol) = (s.inbox(&s.alice), s.inbox(&s.bob), s.inbox(&s.carol));
    let only = |action: &str| vec![json!({ "action": action, "tunnel_id": s.nas })];

    let done = s.change(&s.alice, s.share_with_group(ops, View, &[s.pi])).await.unwrap();
    let share = *done.after.shares.keys().next().unwrap();
    assert_eq!(
        to_bob.all(),
        [json!({ "action": "TUNNEL-SHARED", "details": "Tunnel \"nas\" has been shared with you through the group \"ops\"", "tunnel_id": s.nas, "shared_by": "alice", "permission_type": "view", "group": "ops" })]
    );
    assert_eq!(to_alice.all(), only("TUNNEL-SHARED"), "the owner's page refreshes");

    let edit = |level, accounts: &[i64], end: Option<&str>| Change::EditGroupShare { share, level, accounts: Some(accounts.iter().copied().collect()), expires_at: end.map(|e| Some(e.into())) };
    s.change(&s.alice, edit(Some(Edit), &[s.pi], None)).await.unwrap();
    let details = "Your permission for tunnel \"nas\" through the group \"ops\" is now \"Edit\"";
    assert_eq!(to_bob.all(), [json!({ "action": "TUNNEL-PERMISSION-UPDATED", "details": details, "tunnel_id": s.nas, "old_permission": "view", "new_permission": "edit" })]);
    s.change(&s.alice, edit(None, &[s.pi, s.root], None)).await.unwrap();
    assert_eq!(to_bob.all(), only("TUNNEL-USERNAMES-UPDATED"));
    s.change(&s.alice, edit(None, &[s.pi, s.root], Some("2099-12-31 15:59:00.000000"))).await.unwrap();
    assert_eq!(to_bob.all(), only("TUNNEL-USERNAMES-UPDATED"), "nothing differs yet, but the end shows on their page");
    assert_eq!(to_alice.all(), Vec::<Value>::new());

    s.change(&s.alice, Change::EndGroupShare { share }).await.unwrap();
    assert_eq!(to_bob.all(), [json!({ "action": "TUNNEL-UNSHARED", "details": "Your access to tunnel \"nas\" through the group \"ops\" has ended", "tunnel_id": s.nas })]);
    assert_eq!(to_alice.all(), only("TUNNEL-UNSHARED"));
    assert_eq!(to_carol.all(), Vec::<Value>::new());
    assert_eq!(
        s.log(&["share"]).await.split_off(skip),
        [
            "bob can use \"nas\" through the group \"ops\" (view, accounts pi): alice shared it with the group",
            "bob's access to \"nas\" through the group \"ops\" is now edit, accounts pi (it was view, accounts pi): alice changed what the group gets",
            "bob's access to \"nas\" through the group \"ops\" is now edit, accounts pi, root (it was edit, accounts pi): alice changed what the group gets",
            "bob's access to \"nas\" through the group \"ops\" now ends 2099-12-31 15:59 UTC (it had no end): alice changed what the group gets",
            "bob can no longer use \"nas\" through the group \"ops\": alice stopped sharing it with the group",
        ]
    );
}

#[tokio::test]
async fn what_time_ends_is_told_as_time_and_counted() {
    let Some(s) = Scene::start().await else { return };
    let (dave, erin) = (s.lab.user("dave").await, s.lab.user("erin").await);
    let (ops, day) = (s.group("ops", &[&s.bob]).await, s.group("day-shift", &[&erin]).await);
    let far = Some("2099-01-01 00:00:00.000000".to_string());
    let ending = |change: Change| match change {
        Change::Share { tunnel, person, by, level, accounts, .. } => Change::Share { tunnel, person, by, level, accounts, expires_at: far.clone() },
        other => other,
    };
    // bob 自己的會到期，ops 還給 pi；carol 只有自己的；dave 有暫時的 root 和「管理」；erin 經由 day-shift。
    // bob's own share ends and ops still gives pi; carol has only their own; dave holds root and ADMIN for a while; erin has it through day-shift.
    let give = |group, end| Change::GroupShare { tunnel: s.nas, group, by: s.alice.id, level: View, accounts: [s.pi].into(), expires_at: end };
    let grant = Change::Grant { request: 1, tunnel: s.nas, person: dave.id, by: s.alice.id, level: Some(Admin), accounts: [s.root].into(), until: far.clone().unwrap() };
    let request = "INSERT INTO telepy_access_request (id, tunnel_id, requester_id, username_ids, duration_secs, reason, status, created_at) VALUES (1, ?, ?, '[]', 60, '', 'pending', '')";
    sqlx::query(request).bind(s.nas).bind(dave.id).execute(&s.lab.app.state.db.write).await.unwrap();
    for change in [give(ops, None), ending(s.share(&s.alice, &s.bob, View, &[s.pi])), ending(s.share(&s.alice, &s.carol, View, &[s.pi])), s.share(&s.alice, &dave, View, &[]), grant] {
        s.change(&s.alice, change).await.unwrap();
    }
    let done = s.change(&s.alice, give(day, far.clone())).await.unwrap();
    let day_share = *done.after.shares.iter().find(|(_, x)| x.group == day).unwrap().0;
    let bobs = s.row(&s.bob).await.unwrap().0;
    assert_eq!(access_change::settle_due(&s.lab.app.state).await.unwrap().shares, 0, "nothing ran out yet");

    for (table, column, of) in [
        ("tunnels_tunnelsharing", "expires_at", s.bob.id),
        ("tunnels_tunnelsharing", "expires_at", s.carol.id),
        ("tunnels_tunnelsharing", "permission_until", dave.id),
        ("tunnels_tunnelsharingallowedusername", "expires_at", dave.id),
        ("telepy_group_share", "expires_at", day_share),
    ] {
        s.ran_out(table, column, of).await;
    }
    let kinds = ["share", "group_share", "access_request"];
    let skip = s.log(&kinds).await.len();
    let mut to = [&s.bob, &s.carol, &dave, &erin, &s.alice].map(|who| s.inbox(who));
    let ended = access_change::settle_due(&s.lab.app.state).await.unwrap();
    assert_eq!((ended.shares, ended.temporary), (2, 2));
    assert_eq!(
        s.log(&kinds).await.split_off(skip),
        [
            "The share of \"nas\" with the group \"day-shift\" expired",
            "bob's own share of \"nas\" expired; now through the group \"ops\": view, accounts pi",
            "carol's own share of \"nas\" expired",
            "temporary access for dave ended: root and Admin permission",
            "erin can no longer use \"nas\" through the group \"day-shift\": the group's share expired",
        ]
    );
    assert_eq!(s.row(&s.bob).await, Some((bobs, "view".into(), true)), "the same row, now the group's");
    assert_eq!(s.row(&s.carol).await, None);
    assert_eq!(s.row(&dave).await.map(|(_, level, _)| level), Some("view".into()));
    let [to_bob, to_carol, to_dave, to_erin, to_alice] = to.each_mut().map(|inbox| inbox.all().into_iter().map(|m| (m["action"].as_str().unwrap().to_string(), m["details"].as_str().map(str::to_string))).collect::<Vec<_>>());
    let told = |action: &str, details: &str| (action.to_string(), Some(details.to_string()));
    let still = "have what the group \"ops\" gives: view, accounts pi";
    assert_eq!(to_bob, [told("TUNNEL-UNSHARED", &format!("Your own share of \"nas\" expired. You now {still}"))]);
    assert_eq!(to_carol, [told("TUNNEL-UNSHARED", "Your access to tunnel \"nas\" has ended: the share expired")]);
    assert_eq!(to_dave, [told("TUNNEL-PERMISSION-UPDATED", "Your temporary access on \"nas\" has ended: root and Admin permission")]);
    assert_eq!(to_erin, [told("TUNNEL-UNSHARED", "Your access to tunnel \"nas\" through the group \"day-shift\" has ended")]);
    for expired in [format!("bob's own share of your tunnel \"nas\" expired. They now {still}"), "carol's access to your tunnel \"nas\" expired".to_string()] {
        assert!(to_alice.contains(&told("TUNNEL-UNSHARED", &expired)), "{expired}: {to_alice:?}");
    }

    let again = access_change::settle_due(&s.lab.app.state).await.unwrap();
    assert_eq!((again.shares, again.temporary, s.log(&kinds).await.len()), (0, 0, skip + 5), "each only once");
}

#[tokio::test]
async fn waiting_stops_at_the_next_end_even_one_set_meanwhile() {
    let Some(s) = Scene::start().await else { return };
    let state = &s.lab.app.state;
    let since = util::now_db();
    let started = tokio::time::Instant::now();
    let soon = in_secs(1);
    // 一開始什麼期限都沒有；等的時候有人給了一個 1 秒後到期的。/ No end at first; while it waits someone shares for one second.
    let short = Change::Share { tunnel: s.nas, person: s.bob.id, by: s.alice.id, level: View, accounts: [].into(), expires_at: Some(soon) };
    let wait = wait::within("the wait to stop at bob's end", wait::LIMIT, access_change::wait_until_due(state, &since, Duration::from_secs(600)));
    let ((), given) = tokio::join!(wait, async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        s.change(&s.alice, short).await
    });
    given.unwrap();
    assert!(started.elapsed() >= Duration::from_millis(900), "not before it ends: {:?}", started.elapsed());
    // 期限過了、還沒收：馬上回來。/ Past its end and not dealt with yet: back at once.
    wait::within("an end that has passed", Duration::from_secs(5), access_change::wait_until_due(state, &since, Duration::from_secs(600))).await;
    let ended = access_change::settle_due(state).await.unwrap();
    assert_eq!(ended.shares, 1);
    // 沒有期限了：最多等到說好的時間。/ No ends left: at most as long as asked.
    let started = tokio::time::Instant::now();
    access_change::wait_until_due(state, &ended.at, Duration::from_millis(300)).await;
    assert!(started.elapsed() >= Duration::from_millis(300));
}

#[tokio::test]
async fn a_tunnel_that_asks_first_asks_before_giving_and_never_before_taking() {
    let Some(s) = Scene::start().await else { return };
    s.ask_first().await;
    let ci = s.ci().await;
    let page = format!("https://127.0.0.1/tunnels/{}?tab=access", s.nas);
    for give in s.gives(&s.bob) {
        let before = s.shares().await;
        // 網頁跳出兩步驟驗證；API token 沒辦法確認，附上能做這件事的網頁。/ The web prompts for a second step; an API token can't confirm, and is told the page that can.
        for (token, code, link) in [(&s.alice.token, "step_up_required", None), (&ci, "step_up_refused", Some(page.as_str()))] {
            let r = s.send(token, None, give.clone()).await;
            assert_eq!((r.status, r.json["code"].as_str(), r.json["link"].as_str()), (StatusCode::FORBIDDEN, Some(code), link), "{give:?}: {}", r.text);
        }
        assert_eq!(s.shares().await, before, "{give:?}: refused, so nothing changed");
        let r = s.send(&s.alice.token, Some(&s.alice), give.clone()).await;
        assert!(r.status.is_success(), "{give:?}: {}", r.text);
        assert_ne!(s.shares().await, before, "{give:?}");
    }
    for token in [&s.alice.token, &ci] {
        for take in s.takes(&s.bob) {
            let before = s.shares().await;
            let r = s.send(token, None, take.clone()).await;
            assert!(r.status.is_success(), "{take:?}: {}", r.text);
            assert_ne!(s.shares().await, before, "{take:?}");
        }
        for give in s.gives(&s.bob) {
            assert!(s.send(&s.alice.token, Some(&s.alice), give).await.status.is_success(), "given again, to take with the token");
        }
    }
}

#[tokio::test]
async fn someone_without_a_second_factor_is_sent_to_set_one_up_but_can_still_take_away() {
    let Some(s) = Scene::start().await else { return };
    s.change(&s.alice, s.share(&s.alice, &s.carol, View, &[s.pi])).await.unwrap();
    s.ask_first().await;
    let [share, ..] = s.gives(&s.bob);
    let r = s.send(&s.alice.token, None, share).await;
    assert_eq!(r.json["code"], "step_up_required", "{}", r.text);
    // 網頁接著請 alice 確認；沒有第二因素，所以請去設定。/ The web asks alice to confirm next; with no second factor, it says to set one up.
    let r = s.lab.app.post("/api/auth/step-up", Some(&s.alice.token), json!({})).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("step_up_enroll")), "{}", r.text);
    let r = s.send(&s.alice.token, None, s.unshare(&s.carol, "")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
}

#[tokio::test]
async fn leaving_or_unsharing_never_gives_more() {
    let Some(s) = Scene::start().await else { return };
    let dave = s.lab.user("dave").await;
    let (ops, day) = (s.group("ops", &[&s.bob]).await, s.group("day-shift", &[&s.carol, &dave]).await);
    // bob 自己的比 ops 給的少；carol 和 dave 自己的比 day-shift 給的多。/ bob's own share gives less than ops does; carol's and dave's give more than day-shift.
    let both = [s.pi, s.root];
    for change in [s.share(&s.alice, &s.bob, View, &[]), s.share(&s.alice, &s.carol, Edit, &both), s.share(&s.alice, &dave, Edit, &both), s.share_with_group(ops, Admin, &[]), s.share_with_group(day, View, &[s.pi])] {
        s.change(&s.alice, change).await.unwrap();
    }
    let (before, bobs) = (s.shares().await, s.row(&s.bob).await.unwrap().0);
    // 自己離開不能變多，說了也一樣：那是給管理的人說的。/ Leaving can't give more, whatever it says: only a manager can say so.
    for (by, query, code) in [(&s.bob, "", "leave_gives_more"), (&s.bob, "?back_to_group=true", "leave_gives_more"), (&s.alice, "", "back_to_group")] {
        let r = s.send(&by.token, None, s.unshare(&s.bob, query)).await;
        assert_eq!((r.status, r.json["code"].as_str(), r.json["group"].as_str()), (StatusCode::CONFLICT, Some(code), Some("ops")), "{}", r.text);
        assert_eq!((&r.json["now"]["permission_type"], &r.json["now"]["more"]), (&json!("admin"), &json!(true)), "{}", r.text);
    }
    assert_eq!(s.shares().await, before, "refused, so nothing changed");

    let mut to = [&s.bob, &s.carol, &dave, &s.alice].map(|who| s.inbox(who));
    let mut still = Vec::new();
    for (by, who, query) in [(&s.alice, &s.bob, "?back_to_group=true"), (&s.alice, &s.carol, ""), (&dave, &dave, "")] {
        let r = s.send(&by.token, None, s.unshare(who, query)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        still.push((r.json["now_through"]["group"].clone(), r.json["now_through"]["permission_type"].clone(), r.json["now_through"]["accounts"].clone(), r.json["still_via_groups"].clone()));
    }
    let gives = |group: &str, level: &str, accounts: &[&str]| (json!(group), json!(level), json!(accounts), json!([group]));
    assert_eq!(still, [gives("ops", "admin", &[]), gives("day-shift", "view", &["pi"]), gives("day-shift", "view", &["pi"])]);
    assert_eq!(s.row(&s.bob).await, Some((bobs, "admin".into(), true)), "the same row, now the group's");
    let [to_bob, to_carol, to_dave, to_alice] = to.each_mut().map(|inbox| inbox.all().iter().filter_map(|m| m["details"].as_str().map(str::to_string)).collect::<Vec<_>>());
    assert_eq!(to_bob, ["alice ended your own share of \"nas\". You now have what the group \"ops\" gives: admin"]);
    assert_eq!(to_carol, ["alice ended your own share of \"nas\". You now have what the group \"day-shift\" gives: view, accounts pi"]);
    assert_eq!(to_dave, Vec::<String>::new(), "dave did it, and the answer says it");
    assert_eq!(to_alice, ["dave ended their own share of your tunnel \"nas\". They now have what the group \"day-shift\" gives: view, accounts pi"]);

    // 沒有群組給的人：真的沒有了。/ Someone no group gives it to: really gone.
    let erin = s.lab.user("erin").await;
    s.change(&s.alice, s.share(&s.alice, &erin, View, &[])).await.unwrap();
    let r = s.send(&s.alice.token, None, s.unshare(&erin, "")).await;
    assert_eq!((&r.json["now_through"], &r.json["still_via_groups"], s.row(&erin).await), (&Value::Null, &json!([]), None), "{}", r.text);
}

/// 不能再用的人，放上裝置的金鑰也從清單拿掉，再分享一次不會跟著回來：所以回答說有幾把。還能用的人的不動。
/// Whoever can't use the tunnel any more loses the keys they had listed for the device, and sharing again doesn't bring them back: so the answer says how many. Those of people who still can stay.
#[tokio::test]
async fn the_answer_counts_the_listed_keys_that_went_with_the_access() {
    let Some(s) = Scene::start().await else { return };
    let dave = s.lab.user("dave").await;
    let ops = s.group("ops", &[&s.bob, &s.carol, &dave]).await;
    s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[s.pi])).await.unwrap();
    s.lists_a_key(&s.bob).await;
    let r = s.send(&s.alice.token, None, s.unshare(&s.bob, "")).await;
    assert_eq!((r.status, &r.json["device_keys_removed"]), (StatusCode::OK, &json!(1)), "{}", r.text);

    // 一整個群組：每個人的加起來；dave 有自己的分享。/ A whole group: everybody's together; dave has a share of their own.
    for change in [s.share(&s.alice, &dave, View, &[s.pi]), s.share_with_group(ops, View, &[s.pi])] {
        s.change(&s.alice, change).await.unwrap();
    }
    for who in [&s.bob, &s.carol, &dave] {
        s.lists_a_key(who).await;
    }
    let stop = (Method::DELETE, format!("{}/{}", s.group_shares(), s.share_of(ops).await), Value::Null);
    let r = s.send(&s.alice.token, None, stop).await;
    assert_eq!((r.status, &r.json["device_keys_removed"], &r.json["shares"]), (StatusCode::OK, &json!(2), &json!([])), "{}", r.text);
}

#[tokio::test]
async fn a_change_leaves_one_line_that_says_who_and_with_what() {
    let Some(s) = Scene::start().await else { return };
    let ci = s.ci().await;
    let [share, edit, accounts, forever] = s.gives(&s.bob);
    for (token, call) in [(&s.alice.token, share), (&ci, edit), (&s.alice.token, accounts), (&ci, forever), (&s.bob.token, s.unshare(&s.bob, ""))] {
        let r = s.send(token, None, call.clone()).await;
        assert!(r.status.is_success(), "{call:?}: {}", r.text);
    }
    let want = [
        "alice shared \"nas\" with bob: view, accounts pi, until 2099-01-01 23:59 UTC",
        "alice via API token \"ci\" changed bob's share of \"nas\": permission view → edit",
        "alice changed bob's share of \"nas\": accounts pi → pi, root",
        "alice via API token \"ci\" changed bob's share of \"nas\": end 2099-01-01 23:59 UTC → none",
        "bob left \"nas\"",
    ];
    // 紀錄頁看到的，舊的在前。/ As the Logs page shows it, oldest first.
    let r = s.lab.app.get(&format!("/api/log/ssh/events?tunnel_id={}&limit=500", s.nas), Some(&s.alice.token)).await;
    let shown: Vec<&str> = r.json.as_array().unwrap().iter().filter(|e| e["event"] == "share").filter_map(|e| e["message"].as_str()).collect();
    assert_eq!(shown, want, "{}", r.text);
    assert_eq!(common::log::about(&s.lab.app, &["share"]).await, ["share bob"]);
}

/// 權限、帳號、期限一次改完：一行紀錄、一個通知。沒寫的不動；有一樣不對，就一樣都不改。
/// Level, accounts and end in one go: one line in the log, one notice. What is left out stays; one wrong value and none of it is done.
#[tokio::test]
async fn one_request_changes_level_accounts_and_end() {
    let Some(s) = Scene::start().await else { return };
    s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[s.pi])).await.unwrap();
    let (path, mut inbox) = (format!("/tunnels/share/{}/{}", s.nas, s.bob.id), s.inbox(&s.bob));
    let patch = async |by: &LabUser, body: Value| s.send(&by.token, None, (Method::PATCH, path.clone(), body)).await;
    let (pi, root) = (json!({ "id": s.pi, "username": "pi", "until": null }), json!({ "id": s.root, "username": "root", "until": null }));
    let is_now = |level: &str, accounts: Value, end: Value| json!({ "message": "Share updated", "permission_type": level, "base_permission": null, "permission_until": null, "allowed_target_usernames": accounts, "expires_at": end, "machine_tokens_revoked": 0 });

    let r = patch(&s.alice, json!({ "permission_type": "edit", "allowed_target_username_ids": [s.pi, s.root], "expires_at": "2099-01-01" })).await;
    assert_eq!((r.status, &r.json), (StatusCode::OK, &is_now("edit", json!([pi, root]), json!("2099-01-01T23:59:59Z"))));
    let what = "permission view → edit; accounts pi → pi, root; end none → 2099-01-01 23:59 UTC";
    assert_eq!(s.log(&["share"]).await.pop(), Some(format!("alice changed bob's share of \"nas\": {what}")));
    let told: Vec<Value> = inbox.all().into_iter().map(|m| m["details"].clone()).collect();
    assert_eq!(told, [json!(format!("alice changed your share of \"nas\": {what}"))]);

    for (body, now) in [
        (json!({ "permission_type": "view" }), is_now("view", json!([pi, root]), json!("2099-01-01T23:59:59Z"))),
        (json!({ "allowed_target_username_ids": [s.pi] }), is_now("view", json!([pi]), json!("2099-01-01T23:59:59Z"))),
        (json!({ "expires_at": null }), is_now("view", json!([pi]), Value::Null)),
    ] {
        let r = patch(&s.alice, body.clone()).await;
        assert_eq!((r.status, &r.json), (StatusCode::OK, &now), "{body}: only that");
    }

    let before = (s.shares().await, s.log(&["share"]).await);
    for (by, body, status, error) in [
        (&s.alice, json!({}), 400, json!({ "error": "Nothing to change." })),
        (&s.alice, json!({ "permission_type": "root", "expires_at": "2099-01-01" }), 400, json!({ "error": "Invalid permission type: root. Valid values are: view, edit, admin" })),
        (&s.alice, json!({ "permission_type": "edit", "allowed_target_username_ids": "pi" }), 400, json!({ "error": "allowed_target_username_ids must be a list" })),
        (&s.alice, json!({ "permission_type": "edit", "expires_at": "yesterday" }), 400, json!({ "expires_at": ["Use an ISO date or time, for example 2026-12-31."] })),
        (&s.bob, json!({ "permission_type": "admin" }), 403, json!({ "error": "You do not have permission to manage sharing for this tunnel" })),
    ] {
        let r = patch(by, body.clone()).await;
        assert_eq!((r.status.as_u16(), &r.json), (status, &error), "{body}");
    }
    assert_eq!((s.shares().await, s.log(&["share"]).await), before, "none of it was done");
}

/// 管理的人（不是擁有者）改一個人的分享：對方和擁有者各聽到一次是誰做了什麼，動手的人只有自己的頁面更新。
/// Somebody who manages the tunnel but doesn't own it changes a person's share: that person and the owner each hear once who did what; whoever did it only has their own page refreshed.
#[tokio::test]
async fn the_person_and_the_owner_each_hear_once_who_did_what() {
    let Some(s) = Scene::start().await else { return };
    s.change(&s.alice, s.share(&s.alice, &s.bob, Admin, &[])).await.unwrap();
    let ops = s.group("ops", &[&s.carol]).await;
    let mut to = [&s.alice, &s.bob, &s.carol].map(|who| s.inbox(who));
    let share: Call = (Method::POST, format!("/tunnels/share/{}", s.nas), json!({ "shared_with_user_id": s.carol.id, "permission_type": "view", "allowed_target_username_ids": [s.pi] }));
    let edit: Call = (Method::PATCH, format!("/tunnels/share/{}/{}", s.nas, s.carol.id), json!({ "permission_type": "edit" }));
    let with_ops: Call = (Method::POST, s.group_shares(), json!({ "group_id": ops, "permission_type": "view", "allowed_target_username_ids": [s.pi] }));
    let say = |action: &str, more: Value| {
        let mut said = json!({ "action": action, "tunnel_id": s.nas });
        said.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        said
    };
    let page = |action: &str| vec![say(action, json!({}))];
    for (call, alice, bob, carol) in [
        (
            share.clone(),
            vec![say("TUNNEL-SHARED", json!({ "details": "bob shared your tunnel \"nas\" with carol", "shared_with": "carol", "permission_type": "view" }))],
            page("TUNNEL-SHARED"),
            vec![say("TUNNEL-SHARED", json!({ "details": "Tunnel \"nas\" has been shared with you by bob", "shared_by": "bob", "permission_type": "view" }))],
        ),
        (
            edit.clone(),
            vec![say("TUNNEL-PERMISSION-UPDATED", json!({ "details": "bob changed carol's share of your tunnel \"nas\": permission view → edit", "updated_by": "bob" }))],
            page("TUNNEL-PERMISSION-UPDATED"),
            vec![say("TUNNEL-PERMISSION-UPDATED", json!({ "details": "bob changed your share of \"nas\": permission view → edit", "updated_by": "bob" }))],
        ),
        (
            s.unshare(&s.carol, ""),
            vec![say("TUNNEL-UNSHARED", json!({ "details": "bob revoked access from carol for your tunnel \"nas\"", "revoked_from": "carol" }))],
            page("TUNNEL-UNSHARED"),
            vec![say("TUNNEL-UNSHARED", json!({ "details": "Access to tunnel \"nas\" has been revoked by bob", "revoked_by": "bob" }))],
        ),
        (
            with_ops.clone(),
            vec![say("TUNNEL-SHARED", json!({})), say("TUNNEL-SHARED", json!({ "details": "bob shared your tunnel \"nas\" with the group \"ops\"" }))],
            page("TUNNEL-SHARED"),
            vec![say("TUNNEL-SHARED", json!({ "details": "Tunnel \"nas\" has been shared with you through the group \"ops\"", "shared_by": "bob", "permission_type": "view", "group": "ops" }))],
        ),
        // 本來經由 ops 就有：從此照自己的設定，不是又多了一條通道。/ They had it through ops: settings of their own from now on, not one more tunnel.
        (share.clone(), vec![], page("TUNNEL-PERMISSION-UPDATED"), page("TUNNEL-PERMISSION-UPDATED")),
    ] {
        let r = s.send(&s.bob.token, None, call.clone()).await;
        assert!(r.status.is_success(), "{call:?}: {}", r.text);
        assert_eq!(to.each_mut().map(Inbox::all), [alice, bob, carol], "{call:?}");
    }

    // 自己做的事不會再聽人說一次。/ Nobody is told in words what they did themselves.
    let ends_ops: Call = (Method::DELETE, format!("{}/{}", s.group_shares(), s.share_of(ops).await), Value::Null);
    let own: Call = (Method::PATCH, format!("/tunnels/share/{}/{}", s.nas, s.bob.id), json!({ "permission_type": "edit" }));
    for (by, call) in [(&s.alice, edit), (&s.alice, s.unshare(&s.carol, "")), (&s.alice, ends_ops), (&s.alice, share), (&s.alice, with_ops), (&s.bob, own)] {
        let mut mine = s.inbox(by);
        let r = s.send(&by.token, None, call.clone()).await;
        assert!(r.status.is_success(), "{call:?}: {}", r.text);
        let heard = mine.all();
        assert!(!heard.is_empty() && heard.iter().all(|m| m.get("details").is_none()), "{call:?}: {heard:?}");
    }
}

/// 暫時提高過的分享改了帳號之後：回答說得出提高到什麼時候、之後回到哪個權限，跟名單說的一樣。
/// After the accounts of a share that was raised for a while are changed: the answer says until when the raise lasts and which level it returns to, as the list does.
#[tokio::test]
async fn an_edited_share_says_when_a_raise_ends() {
    let Some(s) = Scene::start().await else { return };
    s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[s.pi])).await.unwrap();
    let asked = s.asks(&s.bob, json!({ "permission": "admin", "duration_secs": 3600 })).await;
    assert_eq!(s.send(&s.alice.token, None, decide(asked, "approve")).await.status, StatusCode::OK);
    let r = s.send(&s.alice.token, None, (Method::PATCH, format!("/tunnels/share/{}/{}", s.nas, s.bob.id), json!({ "allowed_target_username_ids": [s.root] }))).await;
    let list = s.lab.app.get(&format!("/tunnels/shared-users/{}", s.nas), Some(&s.alice.token)).await.json;
    for (key, want) in [("permission_type", Some("admin")), ("base_permission", Some("view")), ("permission_until", list["users"][0]["permission_until"].as_str())] {
        assert_eq!((r.json[key].as_str(), &r.json[key]), (want, &list["users"][0][key]), "{key}: {}", r.text);
    }
    assert!(r.json["permission_until"].is_string(), "{}", r.text);
}

#[tokio::test]
async fn approving_on_a_tunnel_that_asks_first_asks() {
    let Some(s) = Scene::start().await else { return };
    for who in [&s.bob, &s.carol] {
        s.change(&s.alice, s.share(&s.alice, who, View, &[s.pi])).await.unwrap();
    }
    s.ask_first().await;
    let (bobs, carols) = (s.asks(&s.bob, json!({ "account_ids": [s.root], "permission": "edit", "duration_secs": 3600 })).await, s.asks(&s.carol, json!({ "account_ids": [s.root], "duration_secs": 3600 })).await);
    let skip = s.log(&["share", "access_request"]).await.len();

    let before = s.shares().await;
    let r = s.send(&s.alice.token, None, decide(bobs, "approve")).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("step_up_required")), "{}", r.text);
    let waiting = db::access_requests::get(&s.lab.app.state.db, bobs).await.unwrap().unwrap();
    assert_eq!((waiting.status.as_str(), s.shares().await), ("pending", before), "refused: the request still waits, and nobody has more");
    // 確認過就核可；拒絕沒有給誰什麼，不必確認。/ Once confirmed it is approved; declining gives nobody anything, so it asks nothing.
    let approved = s.send(&s.alice.token, Some(&s.alice), decide(bobs, "approve")).await;
    assert_eq!((approved.status, approved.json["status"].as_str()), (StatusCode::OK, Some("approved")), "{}", approved.text);
    let r = s.send(&s.alice.token, None, decide(carols, "deny")).await;
    assert_eq!((r.status, r.json["status"].as_str()), (StatusCode::OK, Some("denied")), "{}", r.text);

    let ends: chrono::DateTime<chrono::Utc> = approved.json["ends_at"].as_str().unwrap().parse().unwrap();
    assert_eq!(
        s.log(&["share", "access_request"]).await.split_off(skip),
        [
            format!("access request #{bobs}: alice approved bob's request for root and Edit permission until {} UTC", ends.format("%Y-%m-%d %H:%M")),
            format!("access request #{carols}: alice declined carol's request for root"),
        ],
        "one line each"
    );
}

#[tokio::test]
async fn an_approval_that_makes_someone_admin_brings_their_group_back() {
    let Some(s) = Scene::start().await else { return };
    let dave = s.lab.user("dave").await;
    // carol 當「管理」時把 nas 分享給自己的群組，後來降成檢視：dave 跟著沒有了。/ As ADMIN carol shared nas with a group of their own; back at VIEW, dave lost it with them.
    s.change(&s.alice, s.share(&s.alice, &s.carol, Admin, &[])).await.unwrap();
    let night = s.own_group(&s.carol, "night-shift", &[&dave]).await;
    let to_night = Change::GroupShare { tunnel: s.nas, group: night, by: s.carol.id, level: View, accounts: [s.pi].into(), expires_at: None };
    s.change(&s.carol, to_night).await.unwrap();
    s.change(&s.alice, Change::Edit { tunnel: s.nas, person: s.carol.id, level: Some(View), accounts: None, expires_at: None }).await.unwrap();
    assert_eq!(s.row(&dave).await, None);
    let kinds = ["share", "access_request"];
    let skip = s.log(&kinds).await.len();

    let request = s.asks(&s.carol, json!({ "permission": "admin", "duration_secs": 3600 })).await;
    let r = s.send(&s.alice.token, None, decide(request, "approve")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!(s.row(&dave).await.map(|(_, level, group)| (level, group)), Some(("view".into(), true)), "as soon as the answer comes back");
    s.ran_out("tunnels_tunnelsharing", "permission_until", s.carol.id).await;
    assert_eq!(access_change::settle_due(&s.lab.app.state).await.unwrap().temporary, 1);
    assert_eq!(s.row(&dave).await, None);

    let mut said = s.log(&kinds).await.split_off(skip);
    assert!(said.remove(1).starts_with(&format!("access request #{request}: alice approved carol's request for Admin permission until ")));
    assert_eq!(
        said,
        [
            format!("access request #{request}: carol asks for Admin permission on nas for 1 hour").as_str(),
            "dave can use \"nas\" through the group \"night-shift\" (view, accounts pi): alice approved the request of carol, who made the group",
            "temporary access for carol ended: Admin permission",
            "dave can no longer use \"nas\" through the group \"night-shift\": the temporary access of carol, who made the group, ended",
        ]
    );
}

#[tokio::test]
async fn a_request_is_decided_once_and_only_while_the_tunnel_is_shared() {
    let Some(s) = Scene::start().await else { return };
    s.change(&s.alice, s.share(&s.alice, &s.carol, Admin, &[])).await.unwrap();
    let wants = json!({ "account_ids": [s.root], "permission": "edit", "duration_secs": 3600 });
    for round in 0..10 {
        s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[])).await.unwrap();
        // 兩個人同時決定：只有一個算數，另一個知道已經有人決定了。/ Two people decide at once: one counts, the other learns somebody already did.
        let request = s.asks(&s.bob, wants.clone()).await;
        let (a, b) = tokio::join!(s.send(&s.alice.token, None, decide(request, "approve")), s.send(&s.carol.token, None, decide(request, if round % 2 == 0 { "approve" } else { "deny" })));
        let mut codes = [(a.status, a.json["code"].clone()), (b.status, b.json["code"].clone())];
        codes.sort_by_key(|(status, _)| status.as_u16());
        assert_eq!(codes, [(StatusCode::OK, Value::Null), (StatusCode::CONFLICT, json!("already_decided"))], "round {round}: {} {}", a.text, b.text);
        let (first, late) = if a.status == StatusCode::OK { (&a, &b) } else { (&b, &a) };
        assert_eq!(late.json["request"], first.json, "round {round}: whoever is late sees by whom, and how");
        // 核可的同時分享被收回：不是先核可再收回，就是已經沒有分享了；最後都沒有。/ Taken away while being approved: approved then taken away, or no share any more. Gone either way.
        s.change(&s.alice, s.end(&s.bob)).await.unwrap();
        s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[])).await.unwrap();
        let request = s.asks(&s.bob, wants.clone()).await;
        let (approve, taken) = tokio::join!(s.send(&s.alice.token, None, decide(request, "approve")), s.send(&s.carol.token, None, s.unshare(&s.bob, "")));
        assert_eq!(taken.status, StatusCode::OK, "round {round}: {}", taken.text);
        let now = db::access_requests::get(&s.lab.app.state.db, request).await.unwrap().unwrap().status;
        match approve.status {
            StatusCode::OK => assert_eq!(now, "approved", "round {round}"),
            _ => assert_eq!((approve.status, now.as_str()), (StatusCode::CONFLICT, "cancelled"), "round {round}: {}", approve.text),
        }
        assert_eq!(s.row(&s.bob).await, None, "round {round}");
    }
}

/// 申請之後成了「管理」：自己的申請還是不能自己決定。/ Somebody who asked and became ADMIN since still can't decide their own request.
#[tokio::test]
async fn nobody_decides_their_own_request() {
    let Some(s) = Scene::start().await else { return };
    s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[])).await.unwrap();
    let request = s.asks(&s.bob, json!({ "account_ids": [s.root], "duration_secs": 3600 })).await;
    s.change(&s.alice, Change::Edit { tunnel: s.nas, person: s.bob.id, level: Some(Admin), accounts: None, expires_at: None }).await.unwrap();
    for answer in ["approve", "deny"] {
        let r = s.send(&s.bob.token, None, decide(request, answer)).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("own_request")), "{}", r.text);
    }
}

#[tokio::test]
async fn groups_ask_before_giving_and_never_before_taking() {
    let Some(s) = Scene::start().await else { return };
    let (admin, dave) = (s.admin(), s.lab.user("dave").await);
    let (ops, night) = (s.group("ops", &[&s.bob]).await, s.own_group(&s.alice, "night-shift", &[&s.bob]).await);
    s.ask_first().await;
    let (kept, own) = (format!("/api/access/share-groups/{ops}"), format!("/api/user/groups/{night}"));
    let with = |group: i64| (Method::POST, s.group_shares(), json!({ "group_id": group, "permission_type": "view", "allowed_target_username_ids": [s.pi] }));

    // 分享給群組，和改它得到什麼。/ Sharing with a group, and changing what it gets.
    s.step(&s.alice, with(ops), true).await;
    let share = format!("{}/{}", s.group_shares(), s.share_of(ops).await);
    s.step(&s.alice, (Method::PATCH, share.clone(), json!({ "permission_type": "edit", "allowed_target_username_ids": [s.pi, s.root] })), true).await;
    s.step(&s.alice, (Method::PATCH, share.clone(), json!({ "permission_type": "view", "allowed_target_username_ids": [s.pi] })), false).await;
    // 誰在管理員維護的群組裡。/ Who is in a group the admins keep.
    s.step(&admin, (Method::POST, format!("{kept}/members"), json!({ "add": [s.carol.id] })), true).await;
    s.step(&admin, (Method::POST, format!("{kept}/members"), json!({ "remove": [s.carol.id] })), false).await;
    s.step(&admin, (Method::PATCH, kept.clone(), json!({ "members": [s.bob.id, s.carol.id] })), true).await;
    s.step(&admin, (Method::PATCH, kept.clone(), json!({ "members": [s.bob.id] })), false).await;
    // 裡面的人都已經有一樣多了，還是要問：之後加入這個群組的人也會拿到。/ It asks even though everyone in it has as much: whoever joins the group later gets it too.
    let r = s.send(&s.alice.token, None, with(night)).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("step_up_required")), "{}", r.text);
    let r = s.send(&s.alice.token, Some(&s.alice), with(night)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
    // 誰在自己的群組裡，和對方自己退出。/ Who is in a group of one's own, and somebody leaving it.
    s.step(&s.alice, (Method::POST, format!("{own}/members"), json!({ "add": [dave.id] })), true).await;
    s.step(&dave, (Method::DELETE, format!("{own}/membership"), Value::Null), false).await;
    s.step(&s.alice, (Method::PATCH, own.clone(), json!({ "members": [dave.id, s.carol.id] })), true).await;
    s.step(&s.alice, (Method::PATCH, own.clone(), json!({ "members": [dave.id] })), false).await;
    // 整個收掉。/ Taking it away altogether.
    s.step(&s.alice, (Method::DELETE, share, Value::Null), false).await;
    s.step(&s.alice, (Method::DELETE, own, Value::Null), false).await;
    s.step(&s.alice, with(ops), true).await;
    s.step(&admin, (Method::DELETE, kept, Value::Null), false).await;
    assert_eq!(s.shares().await, Vec::<String>::new());
}

#[tokio::test]
async fn one_confirmation_covers_every_tunnel_of_the_group() {
    let Some(s) = Scene::start().await else { return };
    let (admin, state, ops) = (s.admin(), &s.lab.app.state, s.group("ops", &[]).await);
    for tunnel in [s.nas, tunnel(&s.lab, &s.alice, "pi-1").await, tunnel(&s.lab, &s.alice, "pi-2").await] {
        let share = Change::GroupShare { tunnel, group: ops, by: s.alice.id, level: View, accounts: [].into(), expires_at: None };
        s.change(&s.alice, share).await.unwrap();
        db::tunnels::set_require_step_up(&state.db, tunnel, true).await.unwrap();
    }
    let mut people = Vec::new();
    for n in 0..60 {
        let new = db::users::NewUser { username: &format!("p{n:02}"), password_hash: "!", email: "", first_name: "", last_name: "" };
        people.push(db::users::create(&state.db, new).await.unwrap().id);
    }
    let count = async |what: &str| sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM {what}")).fetch_one(&state.db.read).await.unwrap();
    let (rows, lines) = ("tunnels_tunnelsharing", "telepy_gateway_event WHERE event = 'share'");

    let add = (Method::POST, format!("/api/access/share-groups/{ops}/members"), json!({ "add": people }));
    let r = s.send(&admin.token, None, add.clone()).await;
    assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("step_up_required")), "{}", r.text);
    assert_eq!((count("telepy_user_group_member").await, count(rows).await, count(lines).await), (0, 0, 0), "refused: nobody is in the group");
    let r = s.send(&admin.token, Some(&admin), add).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    assert_eq!((count("telepy_user_group_member").await, count(rows).await, count(lines).await), (60, 180, 180), "once for all three tunnels");
}

#[tokio::test]
async fn a_group_change_is_made_whole_or_not_at_all() {
    let Some(s) = Scene::start().await else { return };
    let (admin, db) = (s.admin(), &s.lab.app.state.db);
    let ops = s.group("ops", &[&s.bob]).await;
    s.change(&s.alice, s.share_with_group(ops, View, &[s.pi])).await.unwrap();
    let everything = async || {
        let share = "SELECT json_array(permission_type, (SELECT json_group_array(username_id) FROM telepy_group_share_username WHERE group_share_id = s.id)) FROM telepy_group_share s";
        let members = "SELECT json_group_array(user_id) FROM telepy_user_group_member";
        let of = async |sql| sqlx::query_scalar::<_, String>(sql).fetch_one(&db.read).await.unwrap();
        (of(share).await, of(members).await, s.shares().await, s.log(&["share", "group_share"]).await)
    };
    let before = everything().await;
    // 最後一步（每個人那一筆）寫不進去。/ The last step, each person's own row, can't be written.
    for on in ["UPDATE", "INSERT"] {
        sqlx::query(&format!("CREATE TRIGGER no_{on} BEFORE {on} ON tunnels_tunnelsharing BEGIN SELECT RAISE(ABORT, 'no'); END")).execute(&db.write).await.unwrap();
    }
    let share = format!("{}/{}", s.group_shares(), s.share_of(ops).await);
    for (who, call) in [
        (&s.alice, (Method::PATCH, share, json!({ "permission_type": "edit", "allowed_target_username_ids": [s.pi, s.root] }))),
        (&admin, (Method::POST, format!("/api/access/share-groups/{ops}/members"), json!({ "add": [s.carol.id] }))),
    ] {
        let r = s.send(&who.token, None, call.clone()).await;
        assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR, "{call:?}: {}", r.text);
        assert_eq!(everything().await, before, "{call:?}");
    }
}

#[tokio::test]
async fn the_log_says_whose_change_reached_the_people_in_a_group() {
    let Some(s) = Scene::start().await else { return };
    let (admin, dave, erin) = (s.admin(), s.lab.user("dave").await, s.lab.user("erin").await);
    let (ops, night) = (s.group("ops", &[&s.bob]).await, s.own_group(&s.alice, "night-shift", &[&erin]).await);
    let (kept, own) = (format!("/api/access/share-groups/{ops}"), format!("/api/user/groups/{night}"));
    let with = |group: i64, accounts: &[i64]| (Method::POST, s.group_shares(), json!({ "group_id": group, "permission_type": "view", "allowed_target_username_ids": accounts }));
    let mut seen = 0;
    let mut says = async |who: &LabUser, call: Call, want: &[&str]| {
        let r = s.send(&who.token, None, call.clone()).await;
        assert!(r.status.is_success(), "{call:?}: {}", r.text);
        let lines = s.log(&["share", "group_share"]).await.split_off(seen);
        assert_eq!(lines, want, "{call:?}");
        seen += lines.len();
    };

    says(&s.alice, with(ops, &[s.pi]), &["alice shared \"nas\" with the group \"ops\": view, accounts pi, no end", "bob can use \"nas\" through the group \"ops\" (view, accounts pi): alice shared it with the group"]).await;
    let share = format!("{}/{}", s.group_shares(), s.share_of(ops).await);
    says(&admin, (Method::POST, format!("{kept}/members"), json!({ "add": [dave.id] })), &["dave can use \"nas\" through the group \"ops\" (view, accounts pi): admin added them to the group"]).await;
    let more = json!({ "permission_type": "edit", "allowed_target_username_ids": [s.pi, s.root], "expires_at": "2099-01-01" });
    says(
        &s.alice,
        (Method::PATCH, share.clone(), more.clone()),
        &[
            "alice changed the share of \"nas\" with the group \"ops\": permission view → edit; accounts pi → pi, root; end none → 2099-01-01 23:59 UTC",
            "bob's access to \"nas\" through the group \"ops\" is now edit, accounts pi, root, until 2099-01-01 23:59 UTC (it was view, accounts pi): alice changed what the group gets",
            "dave's access to \"nas\" through the group \"ops\" is now edit, accounts pi, root, until 2099-01-01 23:59 UTC (it was view, accounts pi): alice changed what the group gets",
        ],
    )
    .await;
    // 再送一次一樣的：什麼都沒變，就沒有紀錄。/ The same again: nothing changes, so nothing is logged.
    says(&s.alice, (Method::PATCH, share, more), &[]).await;
    says(&admin, (Method::PATCH, kept.clone(), json!({ "name": "ops-2", "members": [s.bob.id] })), &["dave can no longer use \"nas\" through the group \"ops\": admin took them out of the group"]).await;
    says(&admin, (Method::DELETE, kept, Value::Null), &["The share of \"nas\" with the group \"ops-2\" ended: admin deleted the group", "bob can no longer use \"nas\" through the group \"ops-2\": admin deleted the group"]).await;

    says(&s.alice, with(night, &[]), &["alice shared \"nas\" with the personal group \"night-shift\": view, no accounts, no end", "erin can use \"nas\" through the group \"night-shift\" (view, no accounts): alice shared it with the group"]).await;
    says(&erin, (Method::DELETE, format!("{own}/membership"), Value::Null), &["erin left alice's personal group \"night-shift\"", "erin can no longer use \"nas\" through the group \"night-shift\": they left the group"]).await;
    let share = format!("{}/{}", s.group_shares(), s.share_of(night).await);
    says(&s.alice, (Method::DELETE, share, Value::Null), &["alice stopped sharing \"nas\" with the personal group \"night-shift\""]).await;

    // 群組裡的人各讀得到自己的那一行；群組那一行只給管理通道的人，除非是不管理它的人自己做的（退出的 erin、刪掉站台群組的管理員）。
    // People in a group each read their own line; the group's is for who manages the tunnel, unless somebody who doesn't did it themselves (erin, who left; the administrator, who deleted the site's group).
    assert_eq!(common::log::about(&s.lab.app, &["share", "group_share"]).await, ["group_share -", "group_share admin", "group_share erin", "share bob", "share dave", "share erin"]);

    // 給管理員看的：群組本身。/ For the admins: the group itself.
    let admins: Vec<String> = sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE event = 'share_group' ORDER BY id").fetch_all(&s.lab.app.state.db.read).await.unwrap();
    assert_eq!(
        admins,
        [
            "admin created the group \"ops\" with bob",
            "admin changed the group \"ops\": added dave",
            "admin changed the group \"ops\": removed dave",
            "admin changed the group \"ops\": renamed it to \"ops-2\"",
            "admin deleted the group \"ops-2\" (1 tunnel shares ended)",
        ]
    );
}

#[tokio::test]
async fn renaming_an_account_to_one_they_did_not_have_is_giving() {
    let Some(s) = Scene::start().await else { return };
    let spare = account(&s.lab, &s.alice, s.nas, "spare").await;
    s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[s.pi, s.root])).await.unwrap();
    s.ask_first().await;
    let ci = s.ci().await;
    let at = |account: i64| format!("/api/reverse/server/usernames/{account}");
    let to_admin = (Method::PATCH, at(s.pi), json!({ "username": "admin" }));

    for (token, code) in [(&s.alice.token, "step_up_required"), (&ci, "step_up_refused")] {
        let r = s.send(token, None, to_admin.clone()).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some(code)), "{}", r.text);
        let r = s.lab.app.get(&at(s.pi), Some(&s.alice.token)).await;
        assert_eq!(r.json["username"], "pi", "refused, so nothing changed: {}", r.text);
    }
    let r = s.send(&s.alice.token, Some(&s.alice), to_admin.clone()).await;
    assert_eq!((r.status, r.json["username"].as_str()), (StatusCode::OK, Some("admin")), "{}", r.text);
    // 沒有誰變多就不問：沒有人能用的帳號、同一個名字、什麼都沒寫，和刪掉。/ Nobody gains, so nothing is asked: an account nobody may use, the same name again, nothing given, and deleting.
    for (token, call, status) in [
        (&ci, (Method::PATCH, at(spare), json!({ "username": "old" })), StatusCode::OK),
        (&ci, to_admin, StatusCode::OK),
        (&ci, (Method::PATCH, at(s.pi), json!({})), StatusCode::OK),
        (&ci, (Method::DELETE, at(s.root), Value::Null), StatusCode::NO_CONTENT),
        (&s.alice.token, (Method::DELETE, at(s.pi), Value::Null), StatusCode::NO_CONTENT),
    ] {
        let r = s.send(token, None, call.clone()).await;
        assert_eq!(r.status, status, "{call:?}: {}", r.text);
    }
    assert_eq!(
        s.log(&["share"]).await.split_off(1),
        [
            "bob's access to \"nas\" is now view, accounts admin, root (it was view, accounts pi, root): alice renamed the account pi to admin",
            "bob's access to \"nas\" is now view, accounts admin (it was view, accounts admin, root): alice via API token \"ci\" deleted the account root",
            "bob's access to \"nas\" is now view, no accounts (it was view, accounts admin): alice deleted the account admin",
        ]
    );
}

#[tokio::test]
async fn a_new_account_is_not_made_when_its_groups_need_a_confirmation() {
    let Some(s) = Scene::start().await else { return };
    let (admin, db, ops) = (s.admin(), &s.lab.app.state.db, s.group("ops", &[]).await);
    s.change(&s.alice, s.share_with_group(ops, View, &[s.pi])).await.unwrap();
    s.ask_first().await;
    let r = s.lab.app.post("/api/site/settings", Some(&admin.token), json!({ "allow_registration": true })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = s.lab.app.post("/api/auth/register", None, json!({ "username": "erin", "password": "erin-password" })).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text);
    let erin = db::users::by_username(db, "erin").await.unwrap().unwrap().id;
    let everything = async || {
        let of = async |sql: &str| sqlx::query_scalar::<_, String>(sql).fetch_one(&db.read).await.unwrap();
        [
            of("SELECT json_group_array(username || ' ' || is_active) FROM auth_user").await,
            of("SELECT json_group_array(status) FROM telepy_registration").await,
            of("SELECT json_group_array(user_id) FROM telepy_user_group_member").await,
            of("SELECT json_group_array(message) FROM telepy_gateway_event WHERE event IN ('user_created', 'registration', 'share_group', 'share')").await,
        ]
    };

    for (call, status) in [
        ((Method::POST, "/api/user/users".to_string(), json!({ "username": "dave", "groups": [ops] })), StatusCode::CREATED),
        ((Method::POST, format!("/api/user/registrations/{erin}/approve"), json!({ "groups": [ops] })), StatusCode::OK),
    ] {
        let before = everything().await;
        let r = s.send(&admin.token, None, call.clone()).await;
        assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("step_up_required")), "{call:?}: {}", r.text);
        assert_eq!(everything().await, before, "{call:?}: refused, so nobody was let in and nothing was made");
        let r = s.send(&admin.token, Some(&admin), call.clone()).await;
        assert_eq!(r.status, status, "{call:?}: {}", r.text);
    }
    assert_eq!(
        s.log(&["share"]).await,
        ["dave can use \"nas\" through the group \"ops\" (view, accounts pi): admin added them to the group", "erin can use \"nas\" through the group \"ops\" (view, accounts pi): admin added them to the group"]
    );
}

#[tokio::test]
async fn switching_an_account_off_and_on_pauses_and_brings_back_its_groups() {
    let Some(s) = Scene::start().await else { return };
    let (admin, dave) = (s.admin(), s.lab.user("dave").await);
    s.change(&s.alice, s.share(&s.alice, &s.carol, Admin, &[])).await.unwrap();
    let night = s.own_group(&s.carol, "night-shift", &[&dave]).await;
    let to_night = Change::GroupShare { tunnel: s.nas, group: night, by: s.carol.id, level: View, accounts: [s.pi].into(), expires_at: None };
    s.change(&s.carol, to_night).await.unwrap();
    s.ask_first().await;
    let skip = s.log(&["share"]).await.len();

    // 啟用只是恢復以前給過的，所以不問。/ Switching it on only brings back what was given before, so nothing is asked.
    for on in [false, true] {
        let r = s.send(&admin.token, None, (Method::POST, format!("/api/user/users/{}", s.carol.id), json!({ "is_active": on }))).await;
        assert_eq!((r.status, r.json["is_active"].as_bool()), (StatusCode::OK, Some(on)), "{}", r.text);
        assert_eq!(s.row(&dave).await.is_some(), on, "as soon as the answer comes back");
    }
    assert_eq!(
        s.log(&["share"]).await.split_off(skip),
        [
            "dave can no longer use \"nas\" through the group \"night-shift\": admin disabled the account of carol, who made the group",
            "dave can use \"nas\" through the group \"night-shift\" (view, accounts pi): admin enabled the account of carol, who made the group",
        ]
    );
}

#[tokio::test]
async fn deleting_a_tunnel_waits_for_the_change_being_made() {
    let Some(s) = Scene::start().await else { return };
    let state = &s.lab.app.state;
    let held = state.access.hold().await;
    // 刪除排在分享後面。/ The delete queues up behind a share.
    let given = s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[s.pi]));
    let delete = s.send(&s.alice.token, None, (Method::DELETE, format!("/api/reverse/server/keys/{}", s.nas), Value::Null));
    tokio::pin!(given, delete);
    tokio::select! {
        done = &mut given => panic!("it is not its turn yet: {done:?}"),
        () = s.in_line(1) => {}
    }
    tokio::select! {
        done = &mut given => panic!("it is still not its turn: {done:?}"),
        r = &mut delete => panic!("nor is it the delete's: {}", r.text),
        () = s.in_line(2) => {}
    }
    assert!(db::tunnels::by_id(&state.db, s.nas).await.unwrap().is_some());
    drop(held);
    let (given, deleted) = wait::within("the share and the delete", wait::LIMIT, async { tokio::join!(given, delete) }).await;
    given.unwrap();
    assert_eq!(deleted.status, StatusCode::OK, "{}", deleted.text);
    assert_eq!(s.shares().await, Vec::<String>::new(), "the share went with the tunnel");
    // 通道已經不在：之後的改動套不上去，什麼都不留下。/ The tunnel is gone: a later change does not fit, and leaves nothing behind.
    let late = s.change(&s.alice, s.share(&s.alice, &s.carol, View, &[])).await;
    assert!(matches!(late, Err(Stopped::Unfit(Unfit::NoTunnel))), "{late:?}");
    assert_eq!(s.shares().await, Vec::<String>::new());
}

#[tokio::test]
async fn the_list_says_what_someone_would_have_without_their_own_share() {
    let Some(s) = Scene::start().await else { return };
    let dave = s.lab.user("dave").await;
    let ops = s.group("ops", &[&s.bob, &dave]).await;
    for change in [s.share(&s.alice, &s.bob, View, &[]), s.share(&s.alice, &s.carol, View, &[]), s.share_with_group(ops, Edit, &[s.pi])] {
        s.change(&s.alice, change).await.unwrap();
    }
    let list = async |who: &LabUser| {
        let r = s.lab.app.get(&format!("/tunnels/shared-users/{}", s.nas), Some(&who.token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        r.json["users"].as_array().unwrap().iter().map(|u| (u["username"].as_str().unwrap().to_string(), u["without_own"].clone())).collect::<Value>()
    };

    let gives = json!({ "group": "ops", "group_id": ops, "personal": false, "owner": null, "permission_type": "edit", "every_account": false, "accounts": ["pi"], "expires_at": null, "more": true, "from": null });
    assert_eq!(list(&s.alice).await, json!({ "bob": gives, "carol": null, "dave": null }), "dave has it through ops already");
    assert_eq!(list(&s.bob).await, json!({ "bob": null, "carol": null, "dave": null }), "only for those who manage the sharing");
    // 清單說的，就是取消之後真的會有的。/ What the list says is what they really have afterwards.
    let r = s.send(&s.alice.token, None, s.unshare(&s.bob, "?back_to_group=true")).await;
    assert_eq!((r.status, &r.json["now_through"]), (StatusCode::OK, &gives), "{}", r.text);
}

/// 誰分享給對方的：收回一個人的「管理」時，看得出他分享給別人的還在。經由群組有的，看那個群組的分享。
/// Who shared it with someone: when an ADMIN is taken back, what they shared with others is seen to stay. One who has it through a group: that group's share says it.
#[tokio::test]
async fn the_list_says_who_shared_it_with_someone() {
    let Some(s) = Scene::start().await else { return };
    let dave = s.lab.user("dave").await;
    let ops = s.group("ops", &[&dave]).await;
    for (by, change) in [(&s.alice, s.share(&s.alice, &s.carol, Admin, &[])), (&s.carol, s.share(&s.carol, &s.bob, View, &[])), (&s.alice, s.share_with_group(ops, View, &[]))] {
        s.change(by, change).await.unwrap();
    }
    for (who, says) in [(&s.alice, json!({ "bob": "carol", "carol": "alice", "dave": null })), (&s.bob, json!({ "bob": null, "carol": null, "dave": null }))] {
        let r = s.lab.app.get(&format!("/tunnels/shared-users/{}", s.nas), Some(&who.token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        let by = r.json["users"].as_array().unwrap().iter().map(|u| (u["username"].as_str().unwrap().to_string(), u["shared_by"].clone())).collect::<Value>();
        assert_eq!((by, r.json["users"].as_array().unwrap().iter().all(|u| u.get("shared_by").is_some())), (says, true), "as {} sees it", who.username);
    }
}

#[tokio::test]
async fn the_list_says_what_is_left_at_the_end_of_a_share() {
    let Some(s) = Scene::start().await else { return };
    let (dave, erin) = (s.lab.user("dave").await, s.lab.user("erin").await);
    let (ops, leads) = (s.group("ops", &[&s.bob, &s.carol, &dave, &erin]).await, s.group("leads", &[&s.carol, &dave]).await);
    let own = |who: &LabUser, level, account, end: Option<&str>| Change::Share { tunnel: s.nas, person: who.id, by: s.alice.id, level, accounts: [account].into(), expires_at: end.map(Into::into) };
    let gives = |group, level, account, end: Option<&str>| Change::GroupShare { tunnel: s.nas, group, by: s.alice.id, level, accounts: [account].into(), expires_at: end.map(Into::into) };
    let (first, later) = ("2098-01-01 00:00:00.000000", "2099-01-01 00:00:00.000000");
    // ops 的分享比每個人自己的先到期，之後只剩 leads。/ The share with ops ends before anybody's own; after that only leads is left.
    for change in [gives(ops, Edit, s.pi, Some(first)), gives(leads, View, s.root, None), own(&s.bob, View, s.pi, Some(later)), own(&s.carol, Edit, s.pi, Some(later))] {
        s.change(&s.alice, change).await.unwrap();
    }
    // frank 只到那時候是「管理」：他自己的群組，分享上沒有寫期限，也是到那時候為止。/ frank is an ADMIN until then only: the share with his own group has no end written on it, and is over then all the same.
    let (frank, grace) = (s.lab.user("frank").await, s.lab.user("grace").await);
    s.change(&s.alice, Change::Share { tunnel: s.nas, person: frank.id, by: s.alice.id, level: Admin, accounts: [].into(), expires_at: Some(later.into()) }).await.unwrap();
    let crew = s.own_group(&frank, "crew", &[&grace]).await;
    s.change(&frank, Change::GroupShare { tunnel: s.nas, group: crew, by: frank.id, level: View, accounts: [s.pi].into(), expires_at: None }).await.unwrap();
    let list = async |who: &LabUser| {
        let r = s.lab.app.get(&format!("/tunnels/shared-users/{}", s.nas), Some(&who.token)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        r.json["users"].as_array().unwrap().iter().map(|u| (u["username"].as_str().unwrap().to_string(), json!([u["expires_at"], u["after_end"], u["ahead"]]))).collect::<Value>()
    };
    let leads_gives = |more: bool, from: Value| json!({ "group": "leads", "group_id": leads, "personal": false, "owner": null, "permission_type": "view", "every_account": false, "accounts": ["root"], "expires_at": null, "more": more, "from": from });
    let (first, later) = (json!("2098-01-01T00:00:00Z"), json!("2099-01-01T00:00:00Z"));
    // dave 和 erin 只經由群組：dave 的 ops 先到期，之後照 leads；erin 那時候就什麼都沒有了。/ dave and erin have it only through groups: dave's ops ends first and leads counts from then on; erin has nothing left at that moment.
    // 之後的每一次改變，和那時有什麼（null = 什麼都沒有）。/ Every later change, with what is held then (null = nothing).
    let by_leads = json!({ "group": "leads", "group_id": leads, "personal": false, "owner": null, "permission_type": "view", "every_account": false, "accounts": ["root"], "expires_at": null });
    let from = |at: &Value, held: Value| json!([{ "from": at, "held": held }]);
    let says = json!({
        "bob": [later, null, from(&later, Value::Null)],
        "carol": [later, leads_gives(true, Value::Null), from(&later, by_leads.clone())],
        "dave": [null, leads_gives(false, first.clone()), from(&first, by_leads)],
        "erin": [first, null, from(&first, Value::Null)],
        "frank": [later, null, from(&later, Value::Null)],
        "grace": [later, null, from(&later, Value::Null)],
    });
    assert_eq!(list(&s.alice).await, says, "not what ops gives them today");
    let seen = list(&s.bob).await;
    assert!(seen.as_object().unwrap().values().all(|row| row[1].is_null() && row[2].is_null()), "only for those who manage the sharing: {seen}");
    // 沒有期限的，就沒有「到期之後」。/ Without an end there is no "after it".
    s.change(&s.alice, Change::Edit { tunnel: s.nas, person: s.carol.id, level: None, accounts: None, expires_at: Some(None) }).await.unwrap();
    assert_eq!(list(&s.alice).await["carol"], json!([null, null, []]));
}

#[tokio::test]
async fn between_an_end_and_its_settling_people_have_what_comes_next() {
    let Some(s) = Scene::start().await else { return };
    let (state, dave) = (&s.lab.app.state, s.lab.user("dave").await);
    let (ops, leads) = (s.group("ops", &[&s.bob]).await, s.group("leads", &[&s.carol]).await);
    let own = |who: &LabUser, level, accounts: &[i64]| Change::Share { tunnel: s.nas, person: who.id, by: s.alice.id, level, accounts: accounts.iter().copied().collect(), expires_at: Some("2099-01-01 00:00:00.000000".into()) };
    for change in [s.share_with_group(ops, View, &[s.pi]), s.share_with_group(leads, Admin, &[]), own(&s.bob, Edit, &[s.root]), own(&s.carol, Admin, &[]), own(&dave, Edit, &[s.root])] {
        s.change(&s.alice, change).await.unwrap();
    }
    let token = json!({ "name": "carol ci", "scopes": ["tunnels:read"], "account": "pi", "expires_at": "2099-01-01" });
    let r = s.lab.app.post(&format!("/api/reverse/server/{}/machine-tokens", s.nas), Some(&s.carol.token), token).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);

    // 三個人自己的都到期了，還沒有人去收。/ All three of their own shares have run out, and nobody has settled them yet.
    for who in [&s.bob, &s.carol, &dave] {
        s.ran_out("tunnels_tunnelsharing", "expires_at", who.id).await;
    }
    let nas = db::tunnels::by_id(&state.db, s.nas).await.unwrap().unwrap();
    let now = async |who: &LabUser| {
        let level = permissions::effective_for(&state.db, who.id, &nas).await.unwrap().map(|e| e.label());
        let accounts: Vec<String> = permissions::allowed_usernames(&state.db, who.id, &nas).await.unwrap().into_iter().map(|u| u.username).collect();
        (level, accounts.join(" "))
    };
    let want = [(&s.bob, Some("view"), "pi"), (&s.carol, Some("admin"), "pi root"), (&dave, None, "")];
    for (who, level, accounts) in want {
        assert_eq!(now(who).await, (level, accounts.to_string()), "{}", who.username);
    }
    assert_eq!(telepy_server::api::machine_tokens::sweep(state, None).await.unwrap(), 0, "carol manages the tunnel all along, so the token carol made stays");
    // 收掉之後就是剛剛說的那樣。/ Once settled, it is what was said.
    assert_eq!(access_change::settle_due(state).await.unwrap().shares, 3);
    for (who, level, accounts) in want {
        assert_eq!(now(who).await, (level, accounts.to_string()), "{}, settled", who.username);
    }
}

#[tokio::test]
async fn a_group_preview_says_who_ends_up_with_more() {
    let Some(s) = Scene::start().await else { return };
    let (admin, dave, erin) = (s.admin(), s.lab.user("dave").await, s.lab.user("erin").await);
    let (ops, leads) = (s.group("ops", &[&dave]).await, s.group("leads", &[&s.carol]).await);
    let until = Change::Share { tunnel: s.nas, person: s.bob.id, by: s.alice.id, level: View, accounts: [s.pi].into(), expires_at: Some("2099-01-01 00:00:00.000000".into()) };
    for change in [until, s.share_with_group(ops, View, &[s.pi]), s.share_with_group(leads, Admin, &[])] {
        s.change(&s.alice, change).await.unwrap();
    }

    let (path, members) = (format!("/api/access/share-groups/{leads}"), json!({ "members": [s.bob.id, dave.id, erin.id] }));
    let r = s.lab.app.post(&format!("{path}/preview"), Some(&admin.token), members.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let who = |list: &str| r.json[list].as_array().unwrap().iter().map(|p| p["username"].as_str().unwrap()).collect::<Vec<_>>();
    assert_eq!((who("gain"), who("lose"), who("changed")), (vec!["erin"], vec!["carol"], vec!["bob", "dave"]));
    let (nothing, pi) = (json!({ "permission_type": null, "every_account": false, "accounts": [] }), json!({ "permission_type": "view", "every_account": false, "accounts": ["pi"] }));
    let all = json!({ "permission_type": "admin", "every_account": true, "accounts": [] });
    // bob 自己的到期之後才照群組的；dave 馬上變成「管理」。每一刻都說，第一個是現在。
    // bob goes by the group only once their own ends; dave is ADMIN at once. Every moment is told, and the first is now.
    let step = |from: Value, before: &Value, after: &Value, more: bool| json!({ "from": from, "before": before, "after": after, "more": more });
    let on_nas = |before: &Value, from: Value, steps: Value| json!([{ "id": s.nas, "name": "nas", "more": true, "before": before, "after": all, "from": from, "steps": steps }]);
    let end = json!("2099-01-01T00:00:00Z");
    let (bobs, daves) = (json!([step(Value::Null, &pi, &pi, false), step(end.clone(), &nothing, &all, true)]), json!([step(Value::Null, &pi, &all, true)]));
    assert_eq!((&r.json["changed"][0]["tunnels"], &r.json["changed"][1]["tunnels"]), (&on_nas(&nothing, end, bobs), &on_nas(&pi, Value::Null, daves)));

    // 存了之後就是預告的那樣。/ Once saved, it is what the preview said.
    let r = s.send(&admin.token, None, (Method::PATCH, path, members)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let mut now = Vec::new();
    for person in [&s.bob, &s.carol, &dave, &erin] {
        now.push(s.row(person).await.map(|(_, level, _)| level));
    }
    assert_eq!(now, [Some("view".into()), None, Some("admin".into()), Some("admin".into())]);
}

/// 預告裡的每一刻，跟先問再做的清單一樣，只說給管得了那條通道的人：自己的群組分享在一條要到以後才又管得了的通道上，只說這一次改了什麼。
/// A preview tells every moment to those who manage the tunnel only, as the list of asking first does: for a group of one's own on a tunnel one manages again only later, it tells just what this change does.
#[tokio::test]
async fn a_group_preview_tells_every_moment_only_to_those_who_manage_the_tunnel() {
    let Some(s) = Scene::start().await else { return };
    let (leads, readers) = (s.group("leads", &[&s.bob]).await, s.group("readers", &[&s.carol]).await);
    for change in [s.share_with_group(leads, Admin, &[]), s.share_with_group(readers, View, &[])] {
        s.change(&s.alice, change).await.unwrap();
    }
    let night = s.own_group(&s.bob, "night", &[&s.carol]).await;
    s.change(&s.bob, Change::GroupShare { tunnel: s.nas, group: night, by: s.bob.id, level: View, accounts: [s.pi].into(), expires_at: None }).await.unwrap();
    let preview = async || {
        let r = s.lab.app.post(&format!("/api/user/groups/{night}/preview"), Some(&s.bob.token), json!({ "delete": true })).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
        assert_eq!(r.json["changed"][0]["username"], "carol", "{}", r.text);
        r.json["changed"][0]["tunnels"][0].clone()
    };
    let (pi, none) = (json!({ "permission_type": "view", "every_account": false, "accounts": ["pi"] }), json!({ "permission_type": "view", "every_account": false, "accounts": [] }));
    let now = json!([{ "from": null, "before": pi, "after": none, "more": false }]);
    assert_eq!(preview().await, json!({ "id": s.nas, "name": "nas", "more": false, "before": pi, "after": none, "from": null, "steps": now }), "bob is ADMIN through leads");

    // bob 自己有了一份「檢視」，到期之前就管不到這條通道了，群組也暫停到那時候。/ With a VIEW share of their own bob doesn't manage the tunnel until it ends, and the group is paused until then.
    s.change(&s.alice, Change::Share { tunnel: s.nas, person: s.bob.id, by: s.alice.id, level: View, accounts: [].into(), expires_at: Some("2099-01-01 00:00:00.000000".into()) }).await.unwrap();
    assert_eq!(preview().await, json!({ "id": s.nas, "name": "nas", "more": false, "before": pi, "after": none, "from": "2099-01-01T00:00:00Z", "steps": null }), "what carol has at every other moment isn't for bob to know");
}

/// 「誰能用哪條通道」和「誰在哪個群組」都寫在這些資料表裡。/ Who may use which tunnel, and who is in which group, is written in these tables.
pub(crate) const WHO_HAS_WHAT: [&str; 10] = [
    "auth_user", "telepy_registration", "telepy_user_group", "telepy_user_group_member", "telepy_group_share", "telepy_group_share_username", "tunnels_tunnelsharing",
    "tunnels_tunnelsharingallowedusername", "authorized_keys_reverseserverusernames", "telepy_access_request",
];

/// 這些資料表現在的每一格。/ Every cell of these tables as they are now.
pub(crate) async fn cells(db: &db::Db, tables: &[&str]) -> Vec<String> {
    let mut all = Vec::new();
    for table in tables {
        let columns: String = sqlx::query_scalar("SELECT group_concat(quote(name)) FROM pragma_table_info(?)").bind(table).fetch_one(&db.read).await.unwrap();
        let rows = format!("SELECT json_group_array(json_array({})) FROM {table}", columns.replace('\'', "\""));
        all.push(sqlx::query_scalar(&rows).fetch_one(&db.read).await.unwrap());
    }
    all
}

/// 每一條會讓人拿到更多的路由，從每一種登入各試一次：只有剛在網頁上確認過的做得到，其他的都被擋，而且一格資料都沒變。
/// Every route that can give someone more, tried from each kind of sign-in: only the web with a fresh confirmation gets
/// through; the others are refused and not one cell changes.
#[tokio::test]
async fn every_route_that_gives_access_is_covered() {
    let Some(s) = Scene::start().await else { return };
    let (admin, state) = (s.admin(), &s.lab.app.state);
    let r = s.lab.app.post("/api/site/settings", Some(&admin.token), json!({ "allow_registration": true })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let r = s.lab.app.post("/api/auth/register", None, json!({ "username": "frank", "password": "frank-password" })).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.text);
    let frank = db::users::by_username(&state.db, "frank").await.unwrap().unwrap().id;
    // carol 已經有一筆，申請了更多；night（alice 的）和 ops（管理員的）都分享了 nas。每一條路由各讓一個還沒有的人拿到。
    // carol has a share and asked for more; night (alice's) and ops (the admins') both have nas. Each route gives it to
    // someone who had nothing yet.
    let (dave, erin, heidi, ivan, judy) = (s.lab.user("dave").await, s.lab.user("erin").await.id, s.lab.user("heidi").await.id, s.lab.user("ivan").await.id, s.lab.user("judy").await.id);
    let (ops, night, late) = (s.group("ops", &[]).await, s.own_group(&s.alice, "night", &[]).await, s.group("late", &[&dave]).await);
    for change in [s.share(&s.alice, &s.carol, View, &[]), s.share_with_group(ops, View, &[s.pi]), s.share_with_group(night, View, &[s.pi])] {
        s.change(&s.alice, change).await.unwrap();
    }
    let (asked, ops_share) = (s.asks(&s.carol, json!({ "permission": "edit", "duration_secs": 3600 })).await, s.share_of(ops).await);
    s.ask_first().await;

    let sign_in = async |who: &LabUser| {
        let r = s.lab.app.post("/api/auth/tokens", Some(&who.token), json!({ "name": "ci", "scopes": ["tunnels:manage", "tunnels:share"], "confirm": ["tunnels:share"], "expires_at": "never" })).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);
        let cli = crate::cli_admin::oauth_sign_in_with(&s.lab.app, &who.token, "telepy CLI (natlee-mbp)", "http://127.0.0.1:33418/callback", &["tunnels:share"]).await;
        (r.json["secret"].as_str().unwrap().to_string(), cli)
    };
    let (alices, admins) = (sign_in(&s.alice).await, sign_in(&admin).await);
    // API token 和 `telepy login` 各自聽到什麼。能分享的都走得到規矩；管理員維護的群組只在網頁。帳號改名要的是「管理」，登入拿不到它。
    // What an API token and a `telepy login` sign-in hear. With the permission to share both reach the rules; groups the admins keep
    // stay in the web. Renaming an account takes "manage", which a sign-in cannot hold.
    let (rules, closed, accounts) = (("step_up_refused", "step_up_refused"), ("token_route", "token_route"), ("cli_sign_in_required", "second_factor_required"));
    let (kept, own) = (format!("/api/access/share-groups/{ops}"), format!("/api/user/groups/{night}"));
    let to_group = |group: i64| json!({ "group_id": group, "permission_type": "view", "allowed_target_username_ids": [s.pi] });
    let mut routes: Vec<(&LabUser, Call, (&str, &str))> = s.gives(&s.bob).into_iter().map(|call| (&s.alice, call, rules)).collect();
    routes.extend([
        (&s.alice, (Method::PATCH, format!("/api/reverse/server/usernames/{}", s.pi), json!({ "username": "admin" })), ("step_up_refused", "token_scope")),
        (&s.alice, (Method::PATCH, format!("/tunnels/share/{}/{}", s.nas, s.bob.id), json!({ "permission_type": "admin" })), rules),
        (&s.alice, decide(asked, "approve"), rules),
        (&s.alice, (Method::POST, s.group_shares(), to_group(late)), rules),
        (&s.alice, (Method::POST, format!("{own}/members"), json!({ "add": [erin] })), rules),
        (&s.alice, (Method::PATCH, own, json!({ "members": [erin, heidi] })), rules),
        (&admin, (Method::POST, format!("{kept}/members"), json!({ "add": [ivan] })), closed),
        (&admin, (Method::PATCH, kept, json!({ "members": [ivan, judy] })), closed),
        (&s.alice, (Method::PATCH, format!("{}/{ops_share}", s.group_shares()), json!({ "permission_type": "edit" })), rules),
        (&admin, (Method::POST, "/api/user/users".into(), json!({ "username": "grace", "groups": [ops] })), accounts),
        (&admin, (Method::POST, format!("/api/user/registrations/{frank}/approve"), json!({ "groups": [ops] })), accounts),
    ]);

    // 紀錄頁只多了「這個 token 呼叫了什麼」，其他一行都沒有。/ The log says what the token called, and nothing else.
    let told = async || sqlx::query_scalar::<_, String>("SELECT message FROM telepy_gateway_event WHERE event <> 'token_call' ORDER BY id").fetch_all(&state.db.read).await.unwrap();
    for (who, call, (api, cli)) in routes {
        let (secret, sign_in) = if who.id == admin.id { &admins } else { &alices };
        let before = (cells(&state.db, &WHO_HAS_WHAT).await, told().await);
        for (token, code) in [(&who.token, "step_up_required"), (secret, api), (sign_in, cli)] {
            // 就算帶著網頁剛確認過的憑證，token 也不算。/ A confirmation made on the web counts for nothing on a token.
            let r = s.send(token, (code != "step_up_required").then_some(who), call.clone()).await;
            assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some(code)), "{call:?}: {}", r.text);
        }
        // 先問的話說得出會怎樣、還差什麼，也沒有動到東西。會順便做別的事的那兩條不能只問。
        // Asked first, it says what would happen and what is missing, and touches nothing. The two that do other things as well can't only be asked.
        let r = s.send(&who.token, None, asking(&call)).await;
        let reached = r.json["changes"].as_array().is_some_and(|c| !c.is_empty());
        let want = if api == "cli_sign_in_required" { (StatusCode::BAD_REQUEST, Some("no_dry_run"), None, false) } else { (StatusCode::OK, None, Some("step_up_required"), true) };
        assert_eq!((r.status, r.json["code"].as_str(), r.json["refused"]["code"].as_str(), reached), want, "{call:?}: {}", r.text);
        assert_eq!((cells(&state.db, &WHO_HAS_WHAT).await, told().await), before, "{call:?}: refused three times and asked once, so nothing changed");
        let lines = async || s.log(&["share", "access_request"]).await.len();
        let logged = lines().await;
        let r = s.send(&who.token, Some(who), call.clone()).await;
        assert!(r.status.is_success(), "{call:?}: {}", r.text);
        assert!(lines().await > logged, "{call:?}: someone got more, so the log says who");
    }
}

/// 真的裝置、真的 ssh：取消自己的分享、改照群組之後，群組也給的帳號照用（開著的終端機沒斷、金鑰還在裝置上），群組不給的
/// 帳號馬上斷、金鑰也離開裝置。
/// A real device and real ssh: after someone's own share ends and the group takes over, an account the group gives too goes
/// on working (the open terminal stays, their key stays on the device); one it doesn't give is cut and the key comes off.
#[tokio::test]
async fn back_to_the_group_keeps_what_is_still_allowed_and_cuts_the_rest() {
    let Some(lab) = Lab::start().await else { return };
    if sftp_server_bin().is_none() {
        eprintln!("skipping: no sftp-server");
        return;
    }
    // 背景同步裝置上的金鑰：正式環境 main.rs 起的那個。/ The background key sync main.rs starts in production.
    tokio::spawn(telepy_server::device_keys::run(lab.app.state.clone()));
    let (alice, bob) = (lab.user("alice").await, lab.user("bob").await);
    let boxm = lab.machine("box", &[("pi", &[&lab.service]), ("root", &[&lab.service])], false).await;
    for account in ["pi", "root"] {
        boxm.account_home(account);
    }
    let dev = lab.device(&alice, "box", &boxm).await;
    let (id, pi, root) = (dev.tunnel_id, lab.username(&alice, &dev, "pi").await, lab.username(&alice, &dev, "root").await);
    let r = lab.app.post("/api/access/share-groups", Some(&lab.admin_token), json!({ "name": "ops", "members": [bob.id] })).await;
    let to_ops = json!({ "group_id": r.json["created_id"], "permission_type": "view", "allowed_target_username_ids": [pi] });
    lab.share(&alice, &dev, &bob, "edit", &[pi, root]).await;
    let r = lab.app.post(&format!("/api/reverse/server/{id}/group-shares"), Some(&alice.token), to_ops).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text);

    let mine = lab.app.get("/api/reverse/user/keys", Some(&bob.token)).await.json[0]["id"].clone();
    let r = lab.app.post(&format!("/api/reverse/server/{id}/device-keys"), Some(&bob.token), json!({ "user_key_ids": [mine] })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    let has_key = |account: &str| boxm.authorized_keys(account).contains(&bob.key.bare());
    wait::until("bob's key on both accounts", wait::LIMIT, || has_key("pi") && has_key("root")).await;
    let ssh = async |account: &str| lab.laptop_exec(&bob, &[(Hop::Tunnel(&dev), account)], "whereami").await;
    assert_eq!((ssh("pi").await.stdout, ssh("root").await.stdout), ("pi@box".into(), "root@box".into()));
    let (mut as_pi, mut as_root) = (lab.terminal(&bob, &dev, "pi").await.unwrap(), lab.terminal(&bob, &dev, "root").await.unwrap());
    as_pi.expect("login:pi@box").await;
    as_root.expect("login:root@box").await;

    let r = lab.app.delete(&format!("/tunnels/unshare/{id}/{}", bob.id), Some(&alice.token)).await;
    assert_eq!((r.status, &r.json["now_through"]["group"], &r.json["device_keys_removed"]), (StatusCode::OK, &json!("ops"), &json!(0)), "{}", r.text);

    assert_eq!(as_root.wait_closed_reason().await, Some((4009, telepy_server::access_recheck::ENDED_BY.to_string())));
    wait::until("root's key file without bob's key", wait::LIMIT, || !has_key("root")).await;
    assert!(!ssh("root").await.ok, "root is closed to bob");
    as_pi.input("echo still-here\r").await;
    as_pi.expect("still-here").await;
    assert!(has_key("pi"));
    assert_eq!(ssh("pi").await.stdout, "pi@box");
}
