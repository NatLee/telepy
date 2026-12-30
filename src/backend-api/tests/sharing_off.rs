//! 「分享通道」被管理員關掉的人：給不了，收得回。哪種改動算給，一項項在 `access_change/rules.rs` 的單元測試；這裡是每一條路由、個人群組的名單，和排隊時才變的。
//! MCP 的在 `tests/mcp_share.rs`。
//! Somebody whose "Share tunnels" an administrator has turned off can give nothing and take back everything. What counts as giving is told one by one in the unit tests of
//! `access_change/rules.rs`; here it is every route, the list of a personal group, and what changes while a request waits. MCP: `tests/mcp_share.rs`.
use crate::common;

use axum::http::{Method, StatusCode};
use common::lab::LabUser;
use common::{wait, Resp};
use serde_json::{json, Value};
use telepy_server::permissions::Permission::{Admin, Edit, View};

use crate::mcp_share::may_share;
use crate::who_gets_what::{asking, cells, decide, one_after_the_other, Call, Scene, WHO_HAS_WHAT};

/// 沒有叫這個編號的帳號。/ No account has this number.
const NOBODY: i64 = 987_654;

fn told(r: &Resp) -> (StatusCode, Option<&str>, Option<&str>) {
    (r.status, r.json["code"].as_str(), r.json["feature"].as_str())
}

/// 給出去的都被擋，從網頁、從 API token、只問會怎樣都一樣，連帳號的編號對不對都聽不出來；收回的每一樣都做得到，也不用先確認是本人。
/// Whatever gives is refused, from the web, from an API token and when only asked about, and it doesn't even tell whether an account's number is right; everything that takes back is done, and never
/// asks them to confirm it's them.
#[tokio::test]
async fn with_sharing_off_no_route_gives_and_every_one_takes_back() {
    let Some(s) = Scene::start().await else { return };
    let (dave, erin, frank) = (s.lab.user("dave").await.id, s.lab.user("erin").await, s.lab.user("frank").await);
    // carol 有自己的一筆，還在等更多；ops（管理員的）和 night（alice 的）也都有 nas；late 還沒有。/ carol has a share of her own and waits for more; ops (the admins') and night (alice's) have nas as well; late doesn't yet.
    let (ops, late, night) = (s.group("ops", &[]).await, s.group("late", &[]).await, s.own_group(&s.alice, "night", &[&erin, &frank]).await);
    for change in [s.share(&s.alice, &s.carol, Edit, &[s.pi]), s.share_with_group(ops, Edit, &[s.pi]), s.share_with_group(night, View, &[s.pi])] {
        s.change(&s.alice, change).await.unwrap();
    }
    let asked = s.asks(&s.carol, json!({ "permission": "admin", "duration_secs": 3600 })).await;
    let (hers, ops_share, own) = (format!("/tunnels/share/{}/{}", s.nas, s.carol.id), format!("{}/{}", s.group_shares(), s.share_of(ops).await), format!("/api/user/groups/{night}"));
    for path in [format!("{hers}/expiry"), ops_share.clone()] {
        let r = s.send(&s.alice.token, None, (Method::PATCH, path, json!({ "expires_at": "2099-06-01" }))).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text);
    }
    let ci = s.ci().await;
    s.ask_first().await;
    may_share(&s, &s.alice, "deny").await;

    let (post, patch, delete) = (Method::POST, Method::PATCH, Method::DELETE);
    let accounts = |ids: &[i64]| json!({ "allowed_target_username_ids": ids });
    let new = |who: i64| (post.clone(), format!("/tunnels/share/{}", s.nas), json!({ "shared_with_user_id": who, "permission_type": "view", "allowed_target_username_ids": [] }));
    let gives: Vec<Call> = vec![
        new(dave),
        new(NOBODY),
        (patch.clone(), format!("/tunnels/update-permission/{}/{}", s.nas, s.carol.id), json!({ "permission_type": "admin" })),
        (patch.clone(), format!("{hers}/allowed-usernames"), accounts(&[s.pi, s.root])),
        (patch.clone(), format!("{hers}/expiry"), json!({ "expires_at": null })),
        (patch.clone(), format!("{hers}/expiry"), json!({ "expires_at": "2099-12-01" })),
        // 一樣少了，另一樣多了 / less of one thing, more of another
        (patch.clone(), hers.clone(), json!({ "permission_type": "view", "allowed_target_username_ids": [s.pi, s.root] })),
        (post.clone(), s.group_shares(), json!({ "group_id": late, "permission_type": "view", "allowed_target_username_ids": [] })),
        (patch.clone(), ops_share.clone(), json!({ "permission_type": "admin" })),
        (patch.clone(), ops_share.clone(), accounts(&[s.pi, s.root])),
        (patch.clone(), ops_share.clone(), json!({ "expires_at": null })),
        decide(asked, "approve"),
        (post.clone(), "/api/user/groups".into(), json!({ "name": "friends" })),
        (post.clone(), format!("{own}/members"), json!({ "add": [dave] })),
        (post.clone(), format!("{own}/members"), json!({ "add": [NOBODY] })),
        (post.clone(), format!("{own}/members"), json!({ "add": [dave], "remove": [frank.id] })),
        (patch.clone(), own.clone(), json!({ "members": [erin.id, frank.id, dave] })),
        (patch.clone(), own.clone(), json!({ "members": [erin.id, NOBODY] })),
        (post.clone(), format!("{own}/preview"), json!({ "members": [erin.id, dave] })),
    ];
    let db = &s.lab.app.state.db;
    let before = cells(db, &WHO_HAS_WHAT).await;
    for call in &gives {
        for (token, confirmed) in [(&s.alice.token, Some(&s.alice)), (&s.alice.token, None), (&ci, None)] {
            for call in [call.clone(), asking(call)] {
                let r = s.send(token, confirmed, call.clone()).await;
                assert_eq!(told(&r), (StatusCode::FORBIDDEN, Some("feature_disabled"), Some("tunnels.share")), "{call:?}: {}", r.text);
                assert!(r.json["error"].as_str().is_some_and(|why| why.contains("you can make a share smaller")), "it says what still works: {}", r.text);
            }
        }
        assert_eq!(cells(db, &WHO_HAS_WHAT).await, before, "{call:?}: refused, so nothing changed");
    }

    let takes: Vec<Call> = vec![
        (patch.clone(), format!("{hers}/expiry"), json!({ "expires_at": "2099-01-01" })),
        (patch.clone(), format!("/tunnels/update-permission/{}/{}", s.nas, s.carol.id), json!({ "permission_type": "view" })),
        (patch.clone(), format!("{hers}/allowed-usernames"), accounts(&[])),
        (patch.clone(), ops_share.clone(), json!({ "permission_type": "view", "allowed_target_username_ids": [], "expires_at": "2099-01-01" })),
        (delete.clone(), ops_share, Value::Null),
        (patch.clone(), own.clone(), json!({ "name": "Nights", "description": "who is on call" })),
        // 裡面沒有的人，不管有沒有這個帳號，都沒有事要做。/ For somebody who isn't in it there is nothing to do, whether or not there is such an account.
        (post.clone(), format!("{own}/members"), json!({ "remove": [frank.id, dave, NOBODY] })),
        (patch, own.clone(), json!({ "members": [] })),
        (delete, own.clone(), Value::Null),
        decide(asked, "deny"),
        s.unshare(&s.carol, ""),
    ];
    let r = s.send(&s.alice.token, None, (post, format!("{own}/preview"), json!({ "members": [erin.id] }))).await;
    assert_eq!((r.status, r.json["lose"][0]["username"].as_str()), (StatusCode::OK, Some("frank")), "who would lose something can be looked at first: {}", r.text);
    for call in takes {
        let before = cells(db, &WHO_HAS_WHAT).await;
        let r = s.send(&s.alice.token, None, call.clone()).await;
        assert!(r.status.is_success(), "{call:?}: {}", r.text);
        assert_ne!(cells(db, &WHO_HAS_WHAT).await, before, "{call:?}");
    }
    assert_eq!(s.shares().await, Vec::<String>::new());
}

/// 照輪到的那一刻算：等的時候功能被關掉了、名單上的人剛退出，就給不了了。/ What counts is how things are once it is their turn: with the feature turned off, or somebody on the list gone, while it waited, nothing is given any more.
#[tokio::test]
async fn sharing_turned_off_while_a_change_waits_counts() {
    let Some(s) = Scene::start().await else { return };
    let (erin, frank) = (s.lab.user("erin").await, s.lab.user("frank").await);
    let night = s.own_group(&s.alice, "night", &[&erin, &frank]).await;
    s.change(&s.alice, s.share(&s.alice, &s.carol, View, &[s.pi])).await.unwrap();

    // 資料庫裡已經關掉了，伺服器放著的那份還沒作廢：算資料庫的。/ It is off in the database and the server's kept copy isn't cleared yet: the database counts.
    let off = async {
        let mut tx = s.lab.app.state.db.begin_write().await.unwrap();
        assert!(telepy_server::db::features::set_grant_on(&mut tx, "user", s.alice.id, "tunnels.share", Some(false)).await.unwrap());
        tx.commit().await.unwrap();
    };
    let more = (Method::PATCH, format!("/tunnels/update-permission/{}/{}", s.nas, s.carol.id), json!({ "permission_type": "edit" }));
    let ((), r) = one_after_the_other(&s, off, s.send(&s.alice.token, None, more)).await;
    assert_eq!(told(&r), (StatusCode::FORBIDDEN, Some("feature_disabled"), Some("tunnels.share")), "{}", r.text);
    assert_eq!(s.row(&s.carol).await.unwrap().1, "view");

    // alice 要把 frank 拿掉，名單上只留 erin；erin 剛好先退出了，照名單做就會把人放回去。/ alice takes frank out and leaves erin on the list; erin has just left, and going by the list would put them back.
    let turn = s.lab.app.state.access.hold().await;
    let membership = format!("/api/user/groups/{night}/membership");
    let leaves = s.lab.app.delete(&membership, Some(&erin.token));
    let shorter = async {
        s.in_line(1).await;
        s.send(&s.alice.token, None, (Method::PATCH, format!("/api/user/groups/{night}"), json!({ "members": [erin.id] }))).await
    };
    let let_go = async {
        s.in_line(2).await;
        drop(turn);
    };
    let (left, r, ()) = wait::within("both to have had their turn", wait::LIMIT, async { tokio::join!(leaves, shorter, let_go) }).await;
    assert_eq!(left.status, StatusCode::OK, "{}", left.text);
    assert_eq!(told(&r), (StatusCode::FORBIDDEN, Some("feature_disabled"), Some("tunnels.share")), "{}", r.text);
    assert_eq!(telepy_server::db::features::members_of(&s.lab.app.state.db, night).await.unwrap(), [frank.id]);
}

/// 加得了人的人看得到站上有誰：要拿掉的編號不是帳號就說出來，同一次要加的人也不加；是帳號、只是不在裡面的，沒有事要做。
/// Somebody who can add people sees who is on the site: a number to take out that is no account is told, and whoever was to come in with it doesn't; for an account that just isn't in it there is nothing to do.
#[tokio::test]
async fn a_number_that_is_no_account_is_told_to_somebody_who_can_add_people() {
    let Some(s) = Scene::start().await else { return };
    let dave = s.lab.user("dave").await.id;
    let mates = s.own_group(&s.alice, "mates", &[&s.carol]).await;
    let no_account = json!({ "remove": [format!("User {NOBODY} does not exist.")] });
    for (body, wrong, left) in [
        (json!({ "remove": [NOBODY] }), Some(&no_account), vec![s.carol.id]),
        (json!({ "add": [dave], "remove": [s.bob.id, NOBODY] }), Some(&no_account), vec![s.carol.id]),
        (json!({ "add": [dave], "remove": [s.bob.id] }), None, vec![s.carol.id, dave]),
    ] {
        let r = s.send(&s.alice.token, None, (Method::POST, format!("/api/user/groups/{mates}/members"), body.clone())).await;
        assert_eq!((r.status, wrong.unwrap_or(&r.json)), (if wrong.is_some() { StatusCode::BAD_REQUEST } else { StatusCode::OK }, &r.json), "{body}: {}", r.text);
        assert_eq!(telepy_server::db::features::members_of(&s.lab.app.state.db, mates).await.unwrap(), left, "{body}");
    }
}

/// 手上已經沒有通道可以分享的人，自己的群組還是整理得了：拿掉人、改名；放人進來不行，編號對不對聽到的都一樣。
/// Somebody with no tunnel left to share can still tidy up their own groups: take people out, rename. Nobody can be put in, and it sounds the same whether or not the number is right.
#[tokio::test]
async fn a_group_can_be_made_smaller_without_a_tunnel_to_share() {
    let Some(s) = Scene::start().await else { return };
    let (dave, erin): (LabUser, LabUser) = (s.lab.user("dave").await, s.lab.user("erin").await);
    s.change(&s.alice, s.share(&s.alice, &s.bob, Admin, &[])).await.unwrap();
    let mates = s.own_group(&s.bob, "mates", &[&s.carol, &dave]).await;
    s.change(&s.alice, s.end(&s.bob)).await.unwrap();
    let own = format!("/api/user/groups/{mates}");
    let members = async || telepy_server::db::features::members_of(&s.lab.app.state.db, mates).await.unwrap();
    for (method, path, key) in [(Method::POST, format!("{own}/members"), "add"), (Method::PATCH, own.clone(), "members"), (Method::POST, format!("{own}/preview"), "members")] {
        for id in [erin.id, NOBODY] {
            let r = s.send(&s.bob.token, None, (method.clone(), path.clone(), json!({ key: [s.carol.id, id] }))).await;
            assert_eq!((r.status, r.json["code"].as_str()), (StatusCode::FORBIDDEN, Some("no_tunnels")), "{path}: {}", r.text);
        }
    }
    for (method, path, body, left) in [
        (Method::PATCH, own.clone(), json!({ "name": "Old mates", "members": [s.carol.id, dave.id] }), vec![s.carol.id, dave.id]),
        (Method::PATCH, own.clone(), json!({ "members": [dave.id] }), vec![dave.id]),
        (Method::POST, format!("{own}/members"), json!({ "remove": [dave.id, NOBODY] }), vec![]),
    ] {
        let r = s.send(&s.bob.token, None, (method, path.clone(), body.clone())).await;
        assert!(r.status.is_success(), "{path} {body}: {}", r.text);
        assert_eq!(members().await, left, "{path} {body}");
    }
}
