//! 沒辦法再問一次的人（MCP 的 app）說了什麼，做出來就要是什麼；不是的話什麼都不寫、什麼都不記，說出哪裡不一樣。規則的每一種情況在
//! `access_change/only.rs`，這裡看的是它在哪一步判斷：跟著讀到的那一份、輪到的時候、在確認是不是本人之前。
//! What somebody who can't be asked back (an app over MCP) said has to come out just so; if not, nothing is written, nothing is logged, and what
//! differs is told. Every case of the rule is in `access_change/only.rs`; this is about when it is judged: on what was read in its turn, and before the confirmation.
use crate::common;

use std::time::Duration;

use axum::http::StatusCode;
use common::lab::LabUser;
use common::wait;
use serde_json::json;
use telepy_server::access_change::{self, marks, Actor, Ask, Beyond, Change, Done, MemberEdit, Only, Stopped, Unfit, Via};
use telepy_server::db::access_world::Scope;
use telepy_server::permissions::Permission::{self, Admin, Edit, View};
use telepy_server::util;

use crate::who_gets_what::{tunnel, Scene};

/// 這個人接上的 app。/ An app this person has connected.
fn app(who: &LabUser) -> Actor {
    Actor { via: Via::App { name: "notes".into(), sign_in: 44 }, ..Actor::web(who.id, &who.username) }
}

async fn run(s: &Scene, by: &LabUser, change: Change, only: Only) -> Result<Done, Stopped> {
    access_change::run(&s.lab.app.state, Ask { only: Some(only), ..Ask::new(app(by), vec![change]) }).await
}

fn edit(s: &Scene, person: &LabUser, level: Permission, accounts: &[i64], end: Option<&str>) -> Change {
    Change::Edit { tunnel: s.nas, person: person.id, level: Some(level), accounts: Some(accounts.iter().copied().collect()), expires_at: Some(end.map(Into::into)) }
}

/// 這條通道現在是哪一份狀況（`share_list` 會說的那個 `state`）。/ Which state this tunnel is in now (the `state` that `share_list` tells).
async fn state(s: &Scene, tunnel: i64) -> String {
    let state = &s.lab.app.state;
    let (now, _) = access_change::what_if(state, &Scope::tunnel(tunnel), &[]).await.unwrap();
    marks(state, &now, [tunnel]).await.unwrap()[&tunnel].clone()
}

async fn events(s: &Scene) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM telepy_gateway_event").fetch_one(&s.lab.app.state.db.read).await.unwrap()
}

fn beyond(done: Result<Done, Stopped>) -> Beyond {
    match done {
        Err(Stopped::Beyond { why, .. }) => why,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn what_would_not_come_out_as_said_is_neither_done_nor_logged() {
    let Some(s) = Scene::start().await else { return };
    let (dave, erin) = (s.lab.user("dave").await, s.lab.user("erin").await);
    // carol 是「管理」，把 nas 分享給自己的群組；bob 自己有，ops 也給；erin 是「管理」，建了一把通道 token。
    // carol is ADMIN and shares nas with a group of their own; bob has a share and ops gives one too; erin is ADMIN and made a tunnel token.
    for (who, level, accounts) in [(&s.carol, Admin, vec![]), (&s.bob, View, vec![s.pi]), (&erin, Admin, vec![])] {
        s.change(&s.alice, s.share(&s.alice, who, level, &accounts)).await.unwrap();
    }
    let (night, ops) = (s.own_group(&s.carol, "night-shift", &[&dave]).await, s.group("ops", &[&s.bob]).await);
    s.change(&s.carol, Change::GroupShare { by: s.carol.id, tunnel: s.nas, group: night, level: View, accounts: [s.pi].into(), expires_at: None }).await.unwrap();
    s.change(&s.alice, s.share_with_group(ops, Edit, &[s.pi])).await.unwrap();
    let token = json!({ "name": "backup", "scopes": ["tunnels:read"], "account": "pi", "expires_at": "never" });
    let made = s.lab.app.post(&format!("/api/reverse/server/{}/machine-tokens", s.nas), Some(&erin.token), token).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text);

    let (before, logged) = (s.shares().await, events(&s).await);
    let nas = || "nas".to_string();
    let far = "2099-01-01 00:00:00.000000";
    for (what, change, only, want) in [
        ("still in through a group", s.end(&s.bob), Only::default(), Beyond::StillIn { person: "bob".into(), tunnel: nas(), group: "ops".into(), from: None }),
        ("somebody else", s.end(&s.carol), Only::default(), Beyond::Others { people: vec!["dave".into()], tunnel: nas() }),
        ("a token that ends sooner", edit(&s, &erin, Admin, &[], Some(far)), Only::default(), Beyond::Token { made_by: "erin".into(), tokens: vec!["backup".into()], tunnel: nas(), from: Some(far.into()) }),
        ("a token that ends at once", s.end(&erin), Only::default(), Beyond::Token { made_by: "erin".into(), tokens: vec!["backup".into()], tunnel: nas(), from: None }),
        ("another list", s.end(&dave), Only { read: Some((s.nas, "0123456789abcdef".into())), ..Only::default() }, Beyond::Stale { tunnel: nas() }),
    ] {
        assert_eq!(beyond(run(&s, &s.alice, change, only).await), want, "{what}");
        assert_eq!((s.shares().await, events(&s).await), (before.clone(), logged), "{what}: nothing is written and nothing is logged");
    }

    // 跟說的一樣的就做，紀錄寫的是哪個 app。/ What comes out as said is done, and the log says which app it was.
    run(&s, &s.alice, edit(&s, &s.bob, Edit, &[s.root], None), Only::default()).await.unwrap();
    assert_ne!(s.shares().await, before);
    assert!(s.log(&["share"]).await.last().unwrap().starts_with("alice via the app \"notes\" (sign-in 44) "), "{:?}", s.log(&["share"]).await.last());
}

/// 名單變了就先說這個：照舊名單想出來的話，別的都不用看了。說的要是那條通道的那一份，別條的不算。
/// When the list has changed, that is told before anything else: whatever was worked out from the old one needn't be looked at. It has to be that tunnel's, not another one's.
#[tokio::test]
async fn the_list_it_was_worked_out_from_comes_first() {
    let Some(s) = Scene::start().await else { return };
    let router = tunnel(&s.lab, &s.alice, "router").await;
    let ops = s.group("ops", &[&s.bob]).await;
    let (then, elsewhere) = (state(&s, s.nas).await, state(&s, router).await);
    let of = |tunnel: i64, mark: &str| Only { read: Some((tunnel, mark.to_string())), ..Only::default() };
    let stale = |name: &str| Beyond::Stale { tunnel: name.into() };

    let share = || s.share(&s.alice, &s.bob, View, &[s.pi]);
    assert_eq!(beyond(run(&s, &s.alice, share(), of(s.nas, &elsewhere)).await), stale("nas"), "another tunnel's");
    assert_eq!(beyond(run(&s, &s.alice, share(), of(router, &then)).await), stale("router"), "said to be another tunnel's");
    run(&s, &s.alice, share(), of(s.nas, &then)).await.unwrap();

    s.change(&s.alice, s.share_with_group(ops, Edit, &[s.pi])).await.unwrap();
    assert_eq!(beyond(run(&s, &s.alice, share(), of(s.nas, &then)).await), stale("nas"), "though it no longer fits either");
    assert_eq!(beyond(run(&s, &s.alice, s.end(&s.bob), of(s.nas, &then)).await), stale("nas"), "though a group lets them in as well");
    let now = state(&s, s.nas).await;
    assert!(matches!(run(&s, &s.alice, share(), of(s.nas, &now)).await, Err(Stopped::Unfit(Unfit::AlreadyShared))));
    assert!(matches!(beyond(run(&s, &s.alice, s.end(&s.bob), of(s.nas, &now)).await), Beyond::StillIn { .. }));

    // 通道不在了：說的是這個。/ The tunnel is gone: that is what is told.
    access_change::delete_tunnel(&s.lab.app.state, s.nas, || ()).await.unwrap();
    assert!(matches!(run(&s, &s.alice, share(), of(s.nas, &now)).await, Err(Stopped::Unfit(Unfit::NoTunnel))));
}

/// 跟說的不一樣的，在要不要確認是本人之前就說；跟說的一樣也不會繞過確認，管不了通道的人什麼都聽不到。
/// What would come out differently is told before the confirmation is asked for. Coming out as said is no way around it, and somebody who doesn't manage the tunnel hears none of this.
#[tokio::test]
async fn it_is_judged_before_the_confirmation_and_does_not_replace_it() {
    let Some(s) = Scene::start().await else { return };
    let ops = s.group("ops", &[&s.bob]).await;
    s.change(&s.alice, s.share(&s.alice, &s.bob, View, &[s.pi])).await.unwrap();
    s.change(&s.alice, s.share_with_group(ops, Edit, &[s.pi, s.root])).await.unwrap();
    s.ask_first().await;

    assert!(matches!(beyond(run(&s, &s.alice, s.end(&s.bob), Only::default()).await), Beyond::StillIn { .. }));
    let code = |done: Result<Done, Stopped>| match done {
        Err(Stopped::Refused(e)) => (e.status, e.body["code"].as_str().unwrap_or_default().to_string()),
        other => panic!("{other:?}"),
    };
    assert_eq!(code(run(&s, &s.alice, s.share(&s.alice, &s.carol, View, &[s.pi]), Only::default()).await), (StatusCode::FORBIDDEN, "step_up_refused".into()));
    assert_eq!(code(run(&s, &s.carol, s.end(&s.bob), Only::default()).await).0, StatusCode::FORBIDDEN, "carol doesn't manage nas");
    assert!(matches!(run(&s, &s.carol, s.end(&s.bob), Only::default()).await, Err(Stopped::Refused(_))));
}

/// 排在後面的，照輪到時的樣子判斷：等的時候群組又分享給一條沒說到的通道，就不做。
/// Whoever waits is judged by how things stand in their turn: the group has been shared with a tunnel that wasn't said by then, so nothing is done.
#[tokio::test]
async fn a_group_that_reaches_one_more_tunnel_by_its_turn_is_noticed() {
    let Some(s) = Scene::start().await else { return };
    let router = tunnel(&s.lab, &s.alice, "router").await;
    let mates = s.own_group(&s.alice, "mates", &[&s.bob]).await;
    s.change(&s.alice, s.share_with_group(mates, View, &[s.pi])).await.unwrap();
    let state = &s.lab.app.state;
    let queued = |ask: Ask| {
        let state = state.clone();
        tokio::spawn(async move { access_change::run(&state, ask).await })
    };

    let held = state.access.hold().await;
    let further = queued(Ask::new(Actor::web(s.alice.id, "alice"), vec![Change::GroupShare { tunnel: router, group: mates, by: s.alice.id, level: View, accounts: Default::default(), expires_at: None }]));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let only = Only { read: None, tunnels: [(s.nas, "nas".to_string())].into() };
    let add = Change::Members { group: mates, edit: MemberEdit::Delta { add: [s.carol.id].into(), remove: Default::default() } };
    let adding = queued(Ask { only: Some(only), ..Ask::new(app(&s.alice), vec![add]) });
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(held);

    wait::within("the group's second tunnel", wait::LIMIT, further).await.unwrap().unwrap();
    let done = wait::within("the group's new member", wait::LIMIT, adding).await.unwrap();
    assert_eq!(beyond(done), Beyond::Tunnels { group: "mates".into(), missing: vec!["router".into()], extra: vec![], not_theirs: 0 });
    assert_eq!(s.row(&s.carol).await, None);
}

/// 等的時候期限過了：不做，不會給出去又馬上收回來。/ The end passes while it waits: it isn't made, rather than given and taken back at once.
#[tokio::test]
async fn an_end_that_passes_while_waiting_is_no_end_to_give() {
    let Some(s) = Scene::start().await else { return };
    let held = s.lab.app.state.access.hold().await;
    let soon = util::db_time(chrono::Utc::now() + chrono::Duration::try_milliseconds(400).unwrap());
    let share = Change::Share { tunnel: s.nas, person: s.bob.id, by: s.alice.id, level: View, accounts: Default::default(), expires_at: Some(soon) };
    let waiting = s.change(&s.alice, share);
    tokio::pin!(waiting);
    assert!(tokio::time::timeout(Duration::from_millis(600), &mut waiting).await.is_err(), "it is not its turn yet");
    drop(held);
    assert!(matches!(wait::within("alice's turn", wait::LIMIT, waiting).await, Err(Stopped::Unfit(Unfit::Over))));
    assert_eq!((s.row(&s.bob).await, s.log(&["share"]).await), (None, vec![]));
}
