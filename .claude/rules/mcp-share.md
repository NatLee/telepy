---
paths:
  - "src/backend-api/src/mcp/share/**"
  - "src/backend-api/src/access_change/only.rs"
  - "src/backend-api/tests/mcp_share.rs"
  - "src/backend-api/tests/access_as_said.rs"
---

# Sharing tunnels over MCP

A part of `mcp.md`, which loads with every file of its area and lists the other parts.

Five tools, all with `tunnels:share`: `share_list`, `share_set`, `share_remove`, `share_decline`, `share_group_members`. User doc: "Share tunnels" in `docs/mcp.md`. What a change of sharing does, and the log and notices about it: `access-change.md`.

## The rule

**A call says how things are to be, and it is done only when everybody's access, at every moment from then on, comes out as said** (`access_change/only.rs`; `Ask::only`, which the web, REST and the CLI leave empty). Three things follow: nobody changes who wasn't meant; what lasts until some moment really ends there, also through another group; what is said of a group stays the group's affair.

- **There is no asking first.** The web and the CLI show a list and let the person decide; an app can't be asked back, and one that is told "this also reaches dave" would say yes by itself. So it is stopped and sent to where a person sees the list.
- **It is judged in `make`, on the before and after that are written**, not on an earlier answer: a list only knows "now" and one later moment, and the group could be shared with one more tunnel between the look and the write.
- **`state` ties a change to the list it was worked out from.** Without it "bob gets pi and root" from an old list would bring back the `root` somebody just took away. It is told by `share_list` and by the two tools that want it, and counts for its own tunnel only.
- **What somebody loses when a group is meant has to be that group's alone** (`less`): the group gave it to them, and nothing else did. For a new share, a changed one, one that ends, and people put in or taken out alike, each is held against how things would be for them *outside* the group (they alone out of it), and against what the group itself gives (`World::gives`: what its share promises, while it counts): what was approved isn't the group's to take, and goes along only when nothing at all is left. **Keep these in the rule's own words.** "What it promises, paused or not" looked like the same thing and agreed on every sample world; it let an approval end hours early where the group had been ADMIN and was paused by then. Compared with "before" instead, a lower group would look like taking away (it is what was asked for), and real losses went unseen: an approval overwritten by an account the group gives from then on, another group that stops counting because its maker was an admin through this one.
- **Measure a new rule with a full group (200 people, a hundred different ends): nobody's access can be changed while it is worked out.** "How would it be without this person", asked one by one, took 20 s there. So everybody is taken out at once (`outside`), except those whose leaving reaches others (`reaching_others`): who made a group too, and who registered a login account with a namesake on the tunnel (old data: handed back to the owner the two become one). `everybody_out_at_once_is_as_one_by_one` holds both ways against each other on every sample world; a new way for one person's access to reach another's belongs in `reaching_others`.
- The order in `beyond` is the order the reasons are told in: the group's tunnels, whoever asks (no other way of saying it makes that theirs to do), what those who are named would lose, what reaches others. **When a group reaches a tunnel its maker doesn't manage now, that comes before anything else and only the number is told**: a later rule would name a tunnel, a person or a token that is none of theirs.
- What an approval gave for a while stands apart in `share_list` (`for_a_while`), or "give carol the same as bob" makes a raise of three days last for good. Its end is the approval's own: the first moment their row no longer carries it, which is sooner when the share under it is over or a group starts to give the same itself. What they can do after that is in `later`, which has an entry only where that changes: none for that moment means it stays as it was then, because a group gives as much, or another approval does. One field for both was wrong in turns, whichever way it was worked out.

## What an app is told

- **Every answer is put together from fields named here**; no REST answer and no error meant for the web is passed on (`said::stopped`). Those carry emails, the reasons of requests, group descriptions, the beginnings of tokens.
- **"Nothing was changed: " is a promise** and stands in front of everything that wasn't done, in one place (`No::told`). When it can't be known (`Stopped::Failed`, the task broke off) the answer says that, and to look before trying again. After the write nothing can turn an answer into a failure. A missing permission, a feature turned off and a missing argument are told before a tool begins, in the words all tools use.
- **Names are other people's words**: always in quotes, on one line, cut at 150 letters (`said::quoted`). The reason of a request is never given, only that there is one.
- **Where a name is looked up decides what can be learned by guessing.** To give: everybody on the site, but only for somebody who manages a tunnel and may share. To take away: those on the list. To take out of a group: those in it. A name that is nobody's gets three like it at most. What is out of the app's sight or not theirs is told like what doesn't exist.
- Exact names, case included; two that differ only by case are never decided here. `group:` in front only ever says that it is a group, and the name is what follows (`names::group`): one that is itself called `group:x` is told as a name like it when it is the only one and there is no `x`; when both readings together leave more than one, a person picks.
- Each stop says what to do next, and never hands over a finished command or a way round. A terminal is named beside the page only where `telepy share` can do it: not where somebody would get more on a tunnel that asks for a confirmation (`only::web_only`: the same function that refuses it there, asked about getting it as *said*. Taken literally the change leaves an approved account its own end; for another one it has to be taken away and given again, and by then the raise that made it look like nothing more is gone).

## Decided, so it isn't asked again

- **No tool approves a request.** Whoever wants in writes the reason, so an app reading it would be taking orders from them. That is a reminder and not a wall: `share_set` can let the same person in, more crudely (one end for the whole share, and the request goes on waiting), and a personal API token on `/mcp` can approve over REST. The documents say so.
- **Nobody's own access is changed, not even into what it is already**: as on the web and in the CLI, the owner or another ADMIN does that. Leaving the tunnel is named only where nothing would be left of it then (`can_leave`): a group may still let them in, or give more, which the web refuses.
- **Taking somebody out stops while another group still lets them in, now or later** (`still_in`), also when this very app has just put them in. What was said is that they are out; a person sees the list and may mean it anyway.
- A limited app shares its tunnels, with groups too, and never changes who is in one: a group reaches tunnels it doesn't know (on the web `toolsFor` in `lib/aiAccess.ts` leaves the tool out for such an app).
- With "Share tunnels" turned off by an administrator `share_set` and `share_group_members` can only give less, as on the web: the change itself is judged (rule 2 of `access-change.md`). Names are then looked for on the tunnel's own list alone, and nobody is looked up to be put into a group: "there is no such person" would tell who is on the site.
- Somebody whose account is switched off can't be given a share; the one they have can be changed and taken away, as on the web.
- On a tunnel that asks for a confirmation, only taking away works. The refusal links to the page of this very thing.
- A lone date is refused (`terms::until`): the app doesn't know the person's time zone.
- Every changing tool has `destructive_hint`: each can take something away.
- One row in the activity per call, refusals too, with the tunnel as soon as it is known: the owner sees that somebody else's app tried. The owner reads the row, so what was typed stands in it only when the tunnel is that person's to share. A call refused for the scope or the feature leaves the tool and the reason (that of another tool leaves nothing); one that misses an argument leaves none.
- A person who gets in only later on (their group is paused until then) is on the list, so `share_remove` says from when and through what, not "nothing to take away".
- What people are told about a declined request is read before it is written: with a database that can't be read nothing is declined, instead of declined without a line in the log.

Left out on purpose: device keys that go with somebody taken out of a group aren't counted in the answer; a tunnel token made in the milliseconds between the check and the write ends without having been told.

## Adding to it

- A new argument type: `deny_unknown_fields`, every argument required unless leaving it out has one meaning, `#[schemars(inline)]` for an enum (some clients don't follow a `$ref`).
- A new reason to stop: a variant of `Beyond`, a sentence in `said::beyond`, a line in the tables of `only::tests` and `said::tests`; `only::tests::what_is_let_through_comes_out_as_said` then goes over every sample world and every change. That test states the rule on its own, for every kind of change; when it had left out one kind, as the code did, it couldn't see what was wrong there.
- Descriptions stay under 2048 bytes (`the_tools_about_sharing_are_there_and_none_approves`). That is our own caution, no client is known to cut there. Each says when to use the tool, what people get wrong about it, and not to look for a way round.

**Tests:** unit `mcp::share::` and `access_change::only::`; integration `mcp_share::` (over HTTP, the app approved like any other) and `access_as_said::` (when the rule is judged). A rule nobody misses when it is taken out is a missing test case or a rule too many.
