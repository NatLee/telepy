//! 改存取的每一條路都走同一個函式（`access_change::run`）：先算出誰從什麼變成什麼，過了規矩才寫，寫一行紀錄，再告訴大家。
//! Every way to change access goes through one function (`access_change::run`): work out who goes from what to what, write it
//! only once the rules are met, log it, then tell people.
use crate::common;

use std::time::Duration;

use axum::http::StatusCode;
use common::lab::{free_port, Lab, LabUser};
use common::wait;
use serde_json::{json, Value};
use telepy_server::access_change::{self, Actor, Ask, Change, Done, Stopped, Via};
use telepy_server::permissions::Permission::{self, Admin, Edit, View};
use telepy_server::{db, util};

/// alice 的通道 nas（沒有真的裝置）、它的登入帳號，和幾個人。/ alice's tunnel nas (no device behind it), its login accounts, and some people.
struct Scene {
    lab: Lab,
    nas: i64,
    pi: i64,
    root: i64,
    alice: LabUser,
    bob: LabUser,
    carol: LabUser,
}

impl Scene {
    async fn start() -> Option<Scene> {
        let lab = Lab::start().await?;
        let (alice, bob, carol) = (lab.user("alice").await, lab.user("bob").await, lab.user("carol").await);
        let nas = tunnel(&lab, &alice, "nas").await;
        let (pi, root) = (account(&lab, &alice, nas, "pi").await, account(&lab, &alice, nas, "root").await);
        Some(Scene { lab, nas, pi, root, alice, bob, carol })
    }

    /// 在網頁上做這個改動。/ Makes this change, from the web.
    async fn change(&self, by: &LabUser, change: Change) -> Result<Done, Stopped> {
        access_change::run(&self.lab.app.state, Ask::new(web(by), vec![change])).await
    }

    fn share(&self, by: &LabUser, with: &LabUser, level: Permission, accounts: &[i64]) -> Change {
        Change::Share { tunnel: self.nas, person: with.id, by: by.id, level, accounts: accounts.iter().copied().collect(), expires_at: None }
    }

    fn end(&self, person: &LabUser) -> Change {
        Change::End { tunnel: self.nas, person: person.id }
    }

    /// 管理員維護的群組。/ A group the admins keep.
    async fn group(&self, name: &str, members: &[&LabUser]) -> i64 {
        let members: Vec<i64> = members.iter().map(|m| m.id).collect();
        let r = self.lab.app.post("/api/access/share-groups", Some(&self.lab.admin_token), json!({ "name": name, "members": members })).await;
        assert!(r.status.is_success(), "{}", r.text);
        r.json["created_id"].as_i64().unwrap()
    }

    /// 這個人在 nas 上那一筆的（編號、權限、是不是群組給的）。/ This person's row on nas: (id, permission, whether a group gives it).
    async fn row(&self, person: &LabUser) -> Option<(i64, String, bool)> {
        let row = db::sharing::get(&self.lab.app.state.db, self.nas, person.id).await.unwrap()?;
        Some((row.id, row.permission_type, row.group_share_id.is_some()))
    }

    /// nas 上這一種事件的每一行，舊的在前。/ Every line of these kinds on nas, oldest first.
    async fn log(&self, kinds: &[&str]) -> Vec<String> {
        let kinds = json!(kinds).to_string();
        sqlx::query_scalar("SELECT message FROM telepy_gateway_event WHERE tunnel_id = ? AND event IN (SELECT value FROM json_each(?)) ORDER BY id").bind(self.nas).bind(kinds).fetch_all(&self.lab.app.state.db.read).await.unwrap()
    }

    /// 假裝時間到了：把這些欄位的期限改成過去。/ Pretends the time has come: puts these ends in the past.
    async fn ran_out(&self, table: &str, column: &str, person_or_share: i64) {
        let of = if table == "telepy_group_share" { "id = ?" } else { "tunnel_sharing_id IN (SELECT id FROM tunnels_tunnelsharing WHERE shared_with_id = ?)" };
        let of = if table == "tunnels_tunnelsharing" { "shared_with_id = ?" } else { of };
        let sql = format!("UPDATE {table} SET {column} = '2020-01-01 00:00:00.000000' WHERE {column} IS NOT NULL AND {of}");
        assert_ne!(sqlx::query(&sql).bind(person_or_share).execute(&self.lab.app.state.db.write).await.unwrap().rows_affected(), 0, "{table}.{column}");
    }

    fn inbox(&self, person: &LabUser) -> Inbox {
        Inbox(self.lab.app.state.hub.subscribe_user(person.id))
    }
}

/// 一個人收到的站內通知。/ The in-app notifications someone gets.
struct Inbox(tokio::sync::broadcast::Receiver<telepy_server::hub::Msg>);

impl Inbox {
    /// 到目前為止收到的。/ What has come in so far.
    fn all(&mut self) -> Vec<Value> {
        std::iter::from_fn(|| self.0.try_recv().ok()).map(|m| serde_json::from_str::<Value>(&m).unwrap()["message"].clone()).collect()
    }
}

fn web(who: &LabUser) -> Actor {
    Actor { person: Some((who.id, who.username.clone())), via: Via::Web, confirmed: false }
}

async fn tunnel(lab: &Lab, owner: &LabUser, name: &str) -> i64 {
    let key = lab.keygen(&format!("{name}-tunnel"));
    let new = db::tunnels::NewTunnel { user_id: owner.id, host_friendly_name: name, key: &key.public, reverse_port: free_port().into(), description: None };
    db::tunnels::create(&lab.app.state.db, new).await.unwrap().id
}

async fn account(lab: &Lab, owner: &LabUser, tunnel: i64, name: &str) -> i64 {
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
    // 讓它有時間先讀（如果它是先讀再排隊，這裡就會用到舊的）。/ Time for it to read first, if it were to read before its turn.
    tokio::time::sleep(Duration::from_millis(200)).await;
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

    let give = Change::GroupShare { tunnel: s.nas, group: ops, by: s.alice.id, level: View, accounts: [s.pi].into(), expires_at: None };
    let done = s.change(&s.alice, give).await.unwrap();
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
    assert_eq!(to_bob.first().map(|(action, _)| action.as_str()), Some("TUNNEL-UNSHARED"), "their own share did end");
    assert_eq!(to_carol, [told("TUNNEL-UNSHARED", "Your access to tunnel \"nas\" has ended: the share expired")]);
    assert_eq!(to_dave, [told("TUNNEL-PERMISSION-UPDATED", "Your temporary access on \"nas\" has ended: root and Admin permission")]);
    assert_eq!(to_erin, [told("TUNNEL-UNSHARED", "Your access to tunnel \"nas\" through the group \"day-shift\" has ended")]);
    assert!(to_alice.contains(&told("TUNNEL-UNSHARED", "carol's access to your tunnel \"nas\" expired")), "{to_alice:?}");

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
