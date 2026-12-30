//! `share_group_members`：把人放進、拿出這個人自己的群組。群組分享給哪些通道，裡面的人就用得到哪些，所以那些通道要一條條說出來；少說了一條就不做
//! （[`crate::access_change`] 的 `only`）。
//!
//! `share_group_members`: puts people into a group of this person's, or takes them out. Whoever is in it can use every tunnel it is shared with, so
//! those have to be named one by one; with one missing nothing is done (`only` in [`crate::access_change`]).

use super::list::named;
use super::names::{self, Miss};
use super::said::{self, quoted, Voice};
use super::*;
use crate::access_change::{Change, MemberEdit, Only};
use crate::api::personal_groups::{cannot_add, fits, CannotAdd, MAX_MEMBERS};
use crate::db::features::Group;

/// 網頁上改群組的那一頁。/ The page on the web where groups are changed.
const GROUPS: &str = "/tunnels/groups";

impl Call {
    pub(super) async fn members(&mut self, args: ShareGroupMembersArgs) -> Result<Value, No> {
        let edits: Vec<String> = [("add", &args.add), ("take out", &args.remove)].iter().filter(|(_, names)| !names.is_empty()).map(|(what, names)| format!("{what} {}", names.join(", "))).collect();
        self.detail = Some(format!("{}: {}", args.group, if edits.is_empty() { "nobody".to_string() } else { edits.join("; ") }));
        let (db, me, page) = (&self.state.db, &self.p.user, self.page(GROUPS));
        // 加人可能要先確認是本人（那要看群組通到哪些通道），所以只說網頁；只拿出來的話終端機也行。/ Putting somebody in may take a confirmation (it depends on the tunnels the group reaches), so only the web is named; taking out alone works in a terminal as well.
        let voice = Voice { page: &page, terminal: args.add.is_empty(), tz: self.tz() };
        if self.p.tunnel_ids.is_some() {
            return Err(No::Said(format!("this app was limited to some of the person's tunnels when it was connected, and a group can reach others as well. They can change who is in it themselves at {page}.")));
        }

        let own = db::features::personal_groups(db, me.id).await?;
        let group = names::group(&args.group, &own, Group::label, |g| g.id).map_err(|why| {
            let name = args.group.strip_prefix("group:").unwrap_or(&args.group);
            No::Said(match why {
                Miss::Unknown { near } => {
                    let near: Vec<String> = near.iter().map(|group| named(group)).collect();
                    format!("none of this person's own groups is called {}, and only those can be changed. {}", quoted(name), ask_whom(&near, "for the exact name"))
                }
                Miss::Twice => said::miss(&why, "group", &args.group, voice),
                Miss::OnlyByCase => said::miss(&why, "group", name, voice),
            })
        })?;
        let its_name = quoted(&named(group.label()));

        if args.add.is_empty() && args.remove.is_empty() {
            return Err(No::Said("there is nobody to add and nobody to take out. Ask the person whom they mean.".to_string()));
        }
        // 跟網頁同一道門檻，而且在查任何名字之前：不能放人進來的人，不能靠猜名字問出站上有誰。/ The bar the web has, and before any name is looked up: somebody who can't put anybody in learns no names by guessing.
        if !args.add.is_empty() {
            match cannot_add(&self.state, me).await? {
                Some(CannotAdd::SharingOff) => return Err(No::Said(format!("{}: they can take people out of their groups, but not put anybody in.", said::SHARING_OFF))),
                Some(CannotAdd::NoTunnel) => return Err(No::Said("this person can add people to a group once they own a tunnel or are admin of one.".to_string())),
                None => {}
            }
        }
        let everybody = db::users::all_except(db, &[]).await?;
        let current = db::features::members_of(db, group.id).await?;
        let person = |why: Miss, name: &str| No::Said(said::miss(&why, "person", name, voice));
        let mut add = Vec::new();
        for name in once(&args.add) {
            let (id, .., active) = names::one(name, &everybody, |(_, name, ..)| name, |(id, ..)| *id).map_err(|why| person(why, name))?;
            if *id == me.id {
                return Err(No::Said(format!("{} is the person you act for, and nobody needs to be in their own group.", quoted(name))));
            }
            if !active {
                return Err(No::Said(said::switched_off(name)));
            }
            add.push(*id);
        }
        let inside: Vec<(i64, &str)> = everybody.iter().filter(|(id, ..)| current.contains(id)).map(|(id, name, ..)| (*id, name.as_str())).collect();
        let mut remove = Vec::new();
        for name in once(&args.remove) {
            let (id, _) = names::one(name, &inside, |(_, name)| name, |(id, _)| *id).map_err(|why| match why {
                Miss::Unknown { near } => No::Said(format!("{} isn't in {its_name}. {}", quoted(name), ask_whom(&near, "whom they mean"))),
                why => person(why, name),
            })?;
            if add.contains(id) {
                return Err(No::Said(format!("{} is both to be added and to be taken out. Ask the person which they mean.", quoted(name))));
            }
            remove.push(*id);
        }
        if !fits(&current, &add, &remove) {
            return Err(No::Said(format!("{its_name} would have more than {MAX_MEMBERS} people then, and it holds no more than that.")));
        }

        let (seen, mut only) = (self.in_sight().await?, Only::default());
        for name in once(&args.tunnels) {
            let found = self.tunnel_called(name, &seen)?;
            only.tunnels.insert(found.id, found.host_friendly_name.clone());
        }
        let those = add.iter().chain(&remove).copied().collect();
        let edit = MemberEdit::Delta { add: add.into_iter().collect(), remove: remove.into_iter().collect() };
        let ask = self.ask(Change::Members { group: group.id, edit }, only);
        let done = access_change::run(&self.state, ask).await.map_err(|why| self.stopped(&why, GROUPS))?;
        Ok(done::in_a_group(&done, group.id, &those, me.id, self.tz()))
    }
}

/// 每個名稱只查一次。/ Every name is looked up once.
fn once(names: &[String]) -> BTreeSet<&String> {
    names.iter().collect()
}

/// 有像的就問是不是那幾個，沒有的話照 `else_` 問。/ Asks whether they mean the ones like it, or `else_` where there are none.
fn ask_whom(near: &[String], else_: &str) -> String {
    if near.is_empty() {
        format!("Ask the person {else_}.")
    } else {
        format!("Ask the person whether they mean {}.", said::list(near, "or"))
    }
}
