//! 通道自己的日誌裡，關於通道本身、它的登入帳號、它後面的區網主機的那幾行怎麼寫：改之前和改之後兩份進來，一句出去，什麼都沒變 = `None`。寫進
//! 日誌的是動手改的地方，在它自己的交易裡（`gateway::event_log::LoggedChange`）。改名和刪掉登入帳號會影響別人能用什麼，所以那兩行在
//! `access_change/headlines.rs`。
//! How a tunnel's own log words what happened to the tunnel itself, to its login accounts and to the LAN hosts behind it: what it was and what it
//! is go in, one line comes out, and `None` when nothing changed. Whoever makes the change writes it, in that change's own
//! transaction (`gateway::event_log::LoggedChange`). Renaming and removing a login account changes what others may use, so those two lines are in
//! `access_change/headlines.rs`.

use std::collections::HashMap;

use sqlx::SqliteConnection;

use crate::access_change::Actor;
use crate::db::lan::{LanHost, LanSchedule};
use crate::db::tunnels::{self, Seen, Tunnel};
use crate::db::{users, Db};
use crate::device_keys::authorized_keys::parse_public_key;
use crate::gateway::event_log::LoggedChange;
use crate::state::AppState;
use crate::terminal_detach::Policy;
use crate::util::{bare_or_quoted, came_and_went, from_to, plural, quoted};

/// 這條通道是別人的 = 那個人的名字（拿別人的精靈代碼建、替主人管理）；自己的 = `None`，那一行就不用說是誰的。
/// The owner's name when the tunnel is somebody else's (made with their code from the wizard, or managed for them); `None` for one's own, which the line needn't say.
pub async fn somebody_elses(db: &Db, by: &Actor, t: &Tunnel) -> sqlx::Result<Option<String>> {
    if by.is(t.user_id) {
        return Ok(None);
    }
    Ok(users::usernames_for(db, &[t.user_id]).await?.remove(&t.user_id))
}

fn the_tunnel(t: &Tunnel, owner: Option<&str>) -> String {
    let whose = owner.map(|owner| format!(" of {owner}")).unwrap_or_default();
    format!("the tunnel {}{whose} (reverse port {})", t.host_friendly_name, t.reverse_port)
}

/// 一條新的通道。`owner`：見 [`somebody_elses`]；`joined`：裝置自己加進來的（一行指令），用哪個帳號。
/// A new tunnel. `owner`: see [`somebody_elses`]; `joined`: the device joined by itself (one command), with which account.
pub fn created(by: &Actor, t: &Tunnel, owner: Option<&str>, joined: Option<&str>) -> String {
    let how = joined.map(|account| format!(" with a one-command install, for the login account {}", bare_or_quoted(account))).unwrap_or_default();
    format!("{by} created {}{how}", the_tunnel(t, owner))
}

/// 一條通道改了什麼，每一行是哪一種。名稱、說明、預設帳號、標籤合成一行；換裝置金鑰、換號碼和三個開關各有自己的。什麼都沒變 = 空的。
/// What was changed of a tunnel, and of what kind each line is. Name, description, default account and labels share one; another device key, another number and
/// the three switches have one each. Empty when nothing changed.
pub fn changed(by: &Actor, was: &Seen, is: &Seen) -> Vec<(&'static str, String)> {
    let account = |name: &Option<String>| name.as_deref().map_or_else(|| "none".to_string(), bare_or_quoted);
    let text = |t: &Option<String>| t.clone().unwrap_or_default();
    let looks: Vec<String> = [
        from_to("name", was.name.as_str(), is.name.as_str(), str::to_string),
        (text(&was.description) != text(&is.description)).then(|| "description changed".to_string()),
        from_to("default account", &was.account, &is.account, account),
        came_and_went(&was.labels, &is.labels, String::clone).map(|said| format!("labels: {said}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    // 只說指紋；只改註解的還是同一把。/ Fingerprints only; with nothing but its comment changed it is the same key.
    let print = |seen: &Seen| parse_public_key(&seen.key).map_or_else(|| "?".to_string(), |key| key.fingerprint);
    let (old, new) = (print(was), print(is));
    let setting = |what: &str| format!("{by} changed tunnel {}: {what}", is.name);
    let after_a_drop = |policy: &str| match Policy::parse(policy) {
        Some(Policy::Never) => "web terminal shells now end as soon as the browser drops",
        Some(Policy::User) | None => "web terminal shells are kept after a drop for each person's chosen time",
    };
    [
        (!looks.is_empty()).then(|| ("tunnel_changed", format!("{by} changed the tunnel {}: {}", was.name, looks.join("; ")))),
        (old != new).then(|| ("device_key_changed", format!("{by} changed the device key of tunnel {}: {old} → {new}", is.name))),
        (was.port != is.port).then(|| ("reverse_port_changed", format!("{by} changed the reverse port of tunnel {}: {} → {}", is.name, was.port, is.port))),
        (was.record_sessions != is.record_sessions)
            .then(|| ("recording_setting", setting(if is.record_sessions { "now records web terminal sessions" } else { "no longer records web terminal sessions" }))),
        (was.require_step_up != is.require_step_up)
            .then(|| ("step_up_setting", setting(if is.require_step_up { "now asks everyone to confirm it's them before a session" } else { "no longer asks for a step-up" }))),
        (was.terminal_detach_policy != is.terminal_detach_policy).then(|| ("terminal_detach_setting", setting(after_a_drop(&is.terminal_detach_policy)))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// 改完之後，還在同一個交易裡：跟改之前（`was`）比，改了什麼就寫什麼。/ After a change, still in its transaction: compared with what it was, a line for whatever changed.
pub async fn tell_changed(change: &mut LoggedChange, by: &Actor, id: i64, was: &Seen) -> sqlx::Result<()> {
    let Some(is) = tunnels::seen(change.conn(), id).await? else { return Ok(()) };
    for (kind, line) in changed(by, was, &is) {
        change.tell_about(by.id(), kind, Some(id), &line).await?;
    }
    Ok(())
}

/// 改一條通道的一樣設定，連同它的那一行；能不能改，叫這裡的已經問過了。`write` 只管寫：有沒有真的改到是前後比出來的，所以兩個人同時要一樣的，只有先到的那
/// 個有一行。回改完的那一列，不在了 = None。
/// Changes one setting of a tunnel, and its line with it; whether this person may was asked by the caller. `write` only writes: whether that changed
/// anything is worked out from before and after, so of two who want the same at once only the first has a line. Answers the row as it is then, None when it is gone.
pub async fn set(state: &AppState, by: &Actor, id: i64, write: impl AsyncFnOnce(&mut SqliteConnection) -> sqlx::Result<()>) -> sqlx::Result<Option<Tunnel>> {
    let mut change = state.gateway.event_log().change().await?;
    let Some(was) = tunnels::seen(change.conn(), id).await? else { return Ok(None) };
    write(change.conn()).await?;
    tell_changed(&mut change, by, id, &was).await?;
    change.commit().await?;
    tunnels::by_id(&state.db, id).await
}

/// 刪掉的通道。`keys_left`：可能還留在裝置上的金鑰；`skipped`：誰叫 Telepy 別等裝置。
/// A deleted tunnel. `keys_left`: keys that may still be on the device; `skipped`: who told Telepy not to wait for the device.
pub fn deleted(by: &Actor, t: &Tunnel, owner: Option<&str>, keys_left: usize, skipped: Option<&str>) -> String {
    let left = if keys_left > 0 { format!("; {} may still be on the device", plural(keys_left, "key", "keys")) } else { String::new() };
    let skipped = skipped.map(|who| format!("; the device was skipped, as {who} asked")).unwrap_or_default();
    format!("{by} deleted {}{left}{skipped}", the_tunnel(t, owner))
}

pub fn account_added(by: &Actor, tunnel: &str, account: &str) -> String {
    format!("{by} added the login account {} to {tunnel}", bare_or_quoted(account))
}

pub fn host_added(by: &Actor, tunnel: &str, h: &LanHost) -> String {
    format!("{by} added the LAN host {} behind {tunnel}", host(h))
}

/// 掃描看到的（port、服務、名稱）不在這裡：那是掃描的事。/ What a scan saw of it (ports, services, its name) is not in here: that is the scan's.
pub fn host_changed(by: &Actor, tunnel: &str, was: &LanHost, is: &LanHost) -> Option<String> {
    let name = |label: &Option<String>| label.as_deref().map_or_else(|| "none".to_string(), quoted);
    let login = |login: &Option<String>| login.as_deref().map_or_else(|| "none".to_string(), bare_or_quoted);
    let changes: Vec<String> = [
        from_to("name", &was.label, &is.label, name),
        from_to("login", &was.username, &is.username, login),
        from_to("SSH port", &was.ssh_port, &is.ssh_port, i64::to_string),
        (was.notes != is.notes).then(|| "note changed".to_string()),
        came_and_went(&was.label_list(), &is.label_list(), String::clone).map(|said| format!("labels: {said}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!changes.is_empty()).then(|| format!("{by} changed the LAN host {} behind {tunnel}: {}", was.address, changes.join("; ")))
}

pub fn host_removed(by: &Actor, tunnel: &str, h: &LanHost) -> String {
    format!("{by} removed the LAN host {} behind {tunnel}", host(h))
}

/// 定時掃描要它做的事，跟之前的比；一樣的 = `None`，那也不必再存一次。跑過了沒、下次什麼時候不算。掃哪裡、用哪個帳號只說變了，現在是什麼在網路頁上。
/// `people`：以誰的身分掃，那個人叫什麼。
/// What a scheduled rescan is to do, compared with before; `None` when it is the same, and then it needn't be saved again either. Whether it ran, and when it
/// runs next, doesn't count. Where it looks and with which account are only said to have changed; what they are now is on the Network page. `people`: what
/// those it runs as are called.
pub fn rescan(by: &Actor, tunnel: &str, was: Option<&LanSchedule>, is: &LanSchedule, people: &HashMap<i64, String>) -> Option<String> {
    let Some(was) = was else { return Some(format!("{by} set a LAN rescan of {tunnel} {}", how_often(is.every_secs))) };
    let person = |id: i64| people.get(&id).map_or_else(|| format!("#{id}"), |name| bare_or_quoted(name));
    let changes: Vec<String> = [
        (was.every_secs != is.every_secs).then(|| format!("{} → {}", how_often(was.every_secs), how_often(is.every_secs))),
        (was.ports_asked() != is.ports_asked()).then(|| "ports changed".to_string()),
        (was.subnets_asked() != is.subnets_asked()).then(|| "subnets changed".to_string()),
        (was.username != is.username).then(|| "account changed".to_string()),
        (was.identify != is.identify).then(|| if is.identify { "now recognises web pages" } else { "no longer recognises web pages" }.to_string()),
        (was.user_id != is.user_id).then(|| format!("runs as {} → {}", person(was.user_id), person(is.user_id))),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!changes.is_empty()).then(|| format!("{by} changed the LAN rescan of {tunnel}: {}", changes.join("; ")))
}

fn how_often(secs: i64) -> String {
    match secs {
        3600 => "every hour".to_string(),
        86_400 => "every day".to_string(),
        604_800 => "every week".to_string(),
        s => format!("every {} h", s / 3600),
    }
}

/// 位址，和人給它的名字。/ Its address, and the name people gave it.
pub fn host(h: &LanHost) -> String {
    h.label.as_deref().map_or_else(|| h.address.clone(), |label| format!("{} ({})", h.address, quoted(label)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tunnel() -> Tunnel {
        Tunnel {
            id: 1,
            user_id: 1,
            host_friendly_name: "nas".into(),
            key: "ssh-ed25519 AAAA".into(),
            reverse_port: 1042,
            description: None,
            default_username_id: None,
            created_at: String::new(),
            updated_at: String::new(),
            require_step_up: false,
            record_sessions: false,
            terminal_detach_policy: "user".into(),
            way_in: None,
            left_at: None,
            left_from: None,
        }
    }

    fn printer() -> LanHost {
        LanHost {
            id: 1,
            tunnel_id: 1,
            address: "192.168.1.5".into(),
            hostname: None,
            mac: None,
            open_ports: "[]".into(),
            ssh_banner: None,
            services: "[]".into(),
            label: Some("printer".into()),
            username: None,
            ssh_port: 22,
            source: "manual".into(),
            first_seen: None,
            last_seen: None,
            checked_at: None,
            notes: None,
            labels: "[]".into(),
            os_check: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn a_tunnel_comes_and_goes() {
        let (nat, t) = (Actor::web(1, "nat"), tunnel());
        for (line, want) in [
            (created(&nat, &t, None, None), "nat created the tunnel nas (reverse port 1042)"),
            (created(&nat, &t, Some("bob"), None), "nat created the tunnel nas of bob (reverse port 1042)"),
            (created(&nat, &t, None, Some("pi")), "nat created the tunnel nas (reverse port 1042) with a one-command install, for the login account pi"),
            (deleted(&nat, &t, None, 0, None), "nat deleted the tunnel nas (reverse port 1042)"),
            (deleted(&nat, &t, Some("bob"), 0, None), "nat deleted the tunnel nas of bob (reverse port 1042)"),
            (deleted(&nat, &t, None, 1, None), "nat deleted the tunnel nas (reverse port 1042); 1 key may still be on the device"),
            (deleted(&nat, &t, None, 2, Some("bob")), "nat deleted the tunnel nas (reverse port 1042); 2 keys may still be on the device; the device was skipped, as bob asked"),
            (account_added(&nat, "nas", "deploy"), "nat added the login account deploy to nas"),
        ] {
            assert_eq!(line, want);
        }
    }

    #[test]
    fn what_changed_of_a_tunnel() {
        const A: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIBFMTLnePuaGOxl3EJT8Df9aGCEHEd2IuBSV2JJk6b7y";
        const B: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOKX9aBPl0tyLIgbvNLVy2ZHYTZbXIuYyTMWz4y3Jsns";
        let [a, b] = [A, B].map(|key| parse_public_key(key).unwrap().fingerprint);
        let nas = Seen {
            name: "nas".into(),
            key: A.into(),
            port: 1042,
            description: None,
            account: Some("pi".into()),
            record_sessions: false,
            require_step_up: false,
            terminal_detach_policy: "user".into(),
            labels: vec!["home".into(), "lab".into()],
        };
        for (is, want) in [
            (nas.clone(), None),
            // 沒有說明和空的說明，看起來一樣。/ No description and an empty one look the same.
            (Seen { description: Some(String::new()), ..nas.clone() }, None),
            (Seen { labels: vec!["lab".into(), "home".into()], ..nas.clone() }, None),
            // 註解換了，還是同一把。/ Another comment, the same key.
            (Seen { key: format!("{A} nas-2026"), ..nas.clone() }, None),
            (Seen { name: "nas2".into(), ..nas.clone() }, Some("name nas → nas2")),
            // 說明寫了什麼不抄進來。/ What it says isn't copied out.
            (Seen { description: Some("the door code is 4821".into()), ..nas.clone() }, Some("description changed")),
            (Seen { account: None, ..nas.clone() }, Some("default account pi → none")),
            (
                Seen { name: "nas2".into(), description: Some("x".into()), account: Some("root".into()), labels: vec!["home".into(), "prod".into()], ..nas.clone() },
                Some("name nas → nas2; description changed; default account pi → root; labels: added prod; removed lab"),
            ),
        ] {
            let want: Vec<_> = want.map(|what| ("tunnel_changed", format!("nat changed the tunnel nas: {what}"))).into_iter().collect();
            assert_eq!(changed(&Actor::web(1, "nat"), &nas, &is), want, "{is:?}");
        }
        // 各有自己的一行的那些，用的是新名稱：先說改名，後面的就看得懂。/ Those with a line of their own use the new name: the renaming is told first, so the rest can be followed.
        let all = Seen { name: "box".into(), key: B.into(), port: 1043, record_sessions: true, require_step_up: true, terminal_detach_policy: "never".into(), ..nas.clone() };
        let (there, back) = (changed(&Actor::web(1, "nat"), &nas, &all), changed(&Actor::web(1, "nat"), &all, &nas));
        assert_eq!(
            there,
            [
                ("tunnel_changed", "nat changed the tunnel nas: name nas → box".to_string()),
                ("device_key_changed", format!("nat changed the device key of tunnel box: {a} → {b}")),
                ("reverse_port_changed", "nat changed the reverse port of tunnel box: 1042 → 1043".to_string()),
                ("recording_setting", "nat changed tunnel box: now records web terminal sessions".to_string()),
                ("step_up_setting", "nat changed tunnel box: now asks everyone to confirm it's them before a session".to_string()),
                ("terminal_detach_setting", "nat changed tunnel box: web terminal shells now end as soon as the browser drops".to_string()),
            ]
        );
        let settings: Vec<&str> = back.iter().skip(3).map(|(_, line)| line.as_str()).collect();
        assert_eq!(
            settings,
            [
                "nat changed tunnel nas: no longer records web terminal sessions",
                "nat changed tunnel nas: no longer asks for a step-up",
                "nat changed tunnel nas: web terminal shells are kept after a drop for each person's chosen time",
            ]
        );
    }

    #[test]
    fn a_machine_on_the_lan() {
        let (nat, a) = (Actor::web(1, "nat"), printer());
        let nameless = LanHost { label: None, ..printer() };
        for (line, want) in [
            (host_added(&nat, "nas", &a), "nat added the LAN host 192.168.1.5 (\"printer\") behind nas"),
            (host_added(&nat, "nas", &nameless), "nat added the LAN host 192.168.1.5 behind nas"),
            (host_removed(&nat, "nas", &a), "nat removed the LAN host 192.168.1.5 (\"printer\") behind nas"),
        ] {
            assert_eq!(line, want);
        }
        for (is, want) in [
            (printer(), None),
            // 掃描又看到了它。/ A scan saw it again.
            (LanHost { open_ports: "[22]".into(), last_seen: Some("2026-12-30 00:00:00".into()), ..printer() }, None),
            (LanHost { label: Some("scanner".into()), ..printer() }, Some("name \"printer\" → \"scanner\"")),
            (nameless, Some("name \"printer\" → none")),
            (LanHost { notes: Some("admin / admin".into()), ..printer() }, Some("note changed")),
            (
                LanHost { username: Some("pi".into()), ssh_port: 2222, labels: "[\"office\"]".into(), ..printer() },
                Some("login none → pi; SSH port 22 → 2222; labels: added office"),
            ),
        ] {
            assert_eq!(host_changed(&nat, "nas", &a, &is), want.map(|what| format!("nat changed the LAN host 192.168.1.5 behind nas: {what}")), "{is:?}");
        }
    }
}
