---
paths:
  - "src/backend-api/src/access_change/**"
  - "src/backend-api/src/db/access_world.rs"
  - "src/backend-api/src/group_shares.rs"
  - "src/backend-api/src/api/sharing.rs"
  - "src/backend-api/src/api/access_requests.rs"
  - "src/backend-api/src/api/personal_groups.rs"
  - "src/backend-api/src/api/usernames.rs"
  - "src/backend-api/tests/who_gets_what.rs"
  - "src/backend-api/tests/share_by_token.rs"
  - "src/backend-api/tests/access_as_said.rs"
  - "src/frontend/src/lib/fallback*.ts"
  - "src/frontend/src/lib/alsoReached*.ts"
  - "src/frontend/src/lib/shareChange*.ts"
  - "src/frontend/src/hooks/useShareModal.ts"
  - "src/frontend/src/hooks/useGroupShares.ts"
  - "src/frontend/src/components/tunnels/ShareChange.tsx"
  - "src/frontend/src/components/tunnels/AccessMove.tsx"
  - "src/frontend/src/components/tunnels/BackToGroup.tsx"
  - "src/frontend/src/components/tunnels/LeaveRefusedDialog.tsx"
  - "src/frontend/src/components/groups/ImpactConfirm.tsx"
---

# Changing who may use a tunnel

A part of `access.md`, which loads with every file of its area and lists the other parts.

**Until 2026-12-25 every route wrote shares itself and a pass over the groups put things right afterwards.** Each path had to remember the rules, and some did not: an API token could hand out a tunnel that asks people to confirm it's them, stopping someone's share could leave them with more through a group and nobody was told, and what a group gave or took was logged without who did it. So the rules moved from the paths to one place, and the paths cannot go round it.

## Where the code is (`src/backend-api/src/`)

- `access_change/mod.rs` — `run` makes one change, or only says what it would do; `check` goes as far as the rules and writes nothing; `what_if` and `preview` say how it would be.
- `access_change/world.rs` — `World`, everything that decides who may use the tunnels in question, in memory. `access_change/apply.rs` — `Change`, every kind of change there is, and what each makes of a `World`.
- `access_change/timeline.rs` — what someone holds at every moment from now on. `access_change/lines.rs` — who goes from what to what: one list for the rules, the log, the notices and the preview.
- `access_change/rules.rs` — `judge`. `access_change/actor.rs` — who does it, with which sign-in, and whether they only ask (`Acting`, the extractor every changing route takes).
- `access_change/asked.rs` — asking first: `dry_run`, `seen`, and the list that answers both (`list`, one entry per person and per group share). `access_change/held.rs` — what somebody holds at one moment, the way every answer and notice writes it. `access_change/told.rs` — the notice to the person whose account made a change outside the web.
- `access_change/only.rs` — for whoever can't be asked back (an app over MCP): only what was said, or nothing (`Ask::only`; why, and in which order: `mcp-share.md`).
- `access_change/marks.rs` — how the sharing of a tunnel stands, as one mark (`state`). `access_change/ending.rs` — the tunnel tokens that end with a change: one list for what is told, what is kept, and what can't be.
- `access_change/words.rs`, `access_change/headlines.rs` — the log's sentences (`Round::log` in `effects.rs` puts them in order). `access_change/answers.rs` — what a refusal, a preview and "what the group would give" look like as JSON. `access_change/effects.rs` — the write with its lines, and what follows it.
- `db/access_world.rs` — reads a `World` and writes back what differs. `group_shares.rs` — which group shares count and what they add up to (pure).

## One way in

`run(state, Ask)`: read the tunnels in question → end whatever has run out there → `World::apply` → `lines` → `judge` → (compare with what was shown; or, with `only`, does it come out as said) → write in one transaction, with the tunnel tokens to keep and every line of the log → check open connections, tell people.

- **Only `db/access_world.rs` writes the tables.** Its `write` takes an `AccessTx`, and only `access_change` can give one; `only_this_file_writes_who_may_use_what` fails on a statement anywhere else. The few exceptions are listed at the top of that file, each with its reason.
- **One change at a time, server-wide** (`Gate`). A change is judged by what is read once it is its turn, so a manager who lost the tunnel while waiting is refused, and the order in the log is the order things happened in. Deleting a tunnel waits its turn as well (`delete_tunnel`).
- **A change and its lines are one write** (`effects.rs::Round::write`, the only way to get a `Round`; how: `logs-audit-tunnels.md`). When a line can't be written nobody's access has changed, and the tokens that were to be kept are still their makers'. What ran out by itself ends all the same (`EventLog::take_back`). Telling people comes after the commit (`Round::follow_up`): it uses `db.write`, which has one connection, and while the transaction is open both would wait for ever.
- **A change is made to the end.** `run` works in a task of its own: a caller who hangs up cannot leave it made and not logged.
- **What had run out before is not put down to the person making the change**: it is ended, written and told first, as time's doing.

## The rules

1. Whoever does it manages the tunnel now: its owner, or ADMIN. And their account works, whatever the change is about (401 `user_inactive`): it is read again once it is their turn (`Ask::scope`), because changes queue.
2. **Taking away never gives more.** Someone with a share of their own goes by it alone; once it ends they go by their groups, which can be more. Leaving by oneself is then refused (409 `leave_gives_more`), and a manager has to say so (409 `back_to_group` until `?back_to_group=true`). Both answers say which group and what it gives (`now`).
3. **Someone getting more takes `tunnels:share` from a token or a sign-in, whatever the route** (403 `token_scope`): renaming a login account somebody else uses can give them more, and that route is open to `tunnels:manage`.
4. **On a tunnel with `require_step_up`, someone getting more needs a confirmation**: in the web the usual prompt (403 `step_up_required`, `apiFetch` asks and sends it once more); a CLI, an API token or an app cannot give one, so it is refused with a link to the tunnel (403 `step_up_refused`). Taking away is always possible. What comes from `telepy admin users`, which confirms by itself, counts as confirmed.
   **A group counts as somebody**: what its share promises whoever is in it (`World::promised`). Sharing with a group asks although nobody is in it, or everyone in it has as much, or its share is paused: people who join later get it, and the join is asked about only when somebody here makes it (a company account that turns up in a synced group is not).

Nobody is there to ask when the company directory, time or the server's console does it, and switching an account on only brings back what was given before: those are not stopped, and are logged like the rest. An administrator without a second factor sets one up in the web's prompt; from elsewhere the account has to be made without the groups that reach such a tunnel.

**"More" is a higher level or one more login account at any moment from now on** (`Timeline::more_than`). ADMIN is every account, those registered later included. Accounts are compared by name: renaming `pi` to `root` gives `root` to whoever holds it. Being less at another moment does not make up for it: a lasting EDIT in place of a temporary ADMIN is less today and more once the temporary one would have ended.

**When a share of someone's own ends and a group still gives, the row turns into the group's in place** (same row id), so terminals, keys and tunnel tokens the group still allows go on and only the rest is cut. This is the same whether it was stopped or its date passed.

## Asking first

**`?dry_run=true` on a route that changes access answers what it would do and writes nothing; `?seen=<mark>` does it only while that is still what would happen** (else 409 `share_changed` with the new list, nothing done). It is the changing route itself that answers, not a preview route beside it, so what is asked and what is done are one computation.

- The list has everyone the change reaches, `named` or not, `before` / `after`, `later` when it differs only from some moment on, and `until` when what they get ends again (`Timeline::more_until`); a group share that promises something else is an entry of its own, which says what it promises even while it is paused (`Held::promised`: it counts again by itself one day); then the tunnel tokens that end, and `refused`, the refusal doing it would hear. Someone who does not manage the tunnel gets the plain 403, not a list.
- The mark is a hash of the list as it is sent, so whatever a person was shown is what is compared. Left out is what the request says itself: which tokens to keep, and the end of an approval, because "8 hours" counts from the moment it is made and would be another list each time (`Change::ends_from_now`). Any other `until` is part of it: somebody was shown "until 18:40".
- **`?state=<mark>` is for whoever also spoke from the tunnel's own list.** What `telepy share` says is put together from `shared-users` and from the answer here; the change can reach the very same people while that list is another one by now, and the sentence is wrong though `seen` still fits. So `shared-users` carries `state` (for managers) and the answers here carry `states`, one for each tunnel in question that whoever asks manages: only when both are equal may they go into one sentence, and sent along, nothing is done once it is another. Everything the list shows is in the mark: the rows, the group shares and who is in those groups, everybody's name and whether they are enabled, the tunnel tokens of others. The time and row ids are not, or it would differ while nothing did (`marks.rs::whatever_a_list_shows_is_in_the_mark_and_nothing_else_is`). **What a list newly shows goes into `marks.rs::mark` too.** Comparing the pieces one by one instead went wrong three reviews in a row: each found one more that had been left out.
- **A tunnel token that is to be kept** (`keep_machine_tokens`) becomes the token of whoever makes the change, who has to manage the tunnel afterwards as well: an ADMIN through the group of the very person they take off doesn't. Then nothing is done at all (409 `cannot_keep`, with `tokens`): a token that has ended doesn't come back, and they said to keep it. The ones that stay are taken over in the same write (`ending::keep`): after it a clean-up elsewhere (`machine_tokens::sweep`) could have revoked them, and before it they would have changed hands for a change that then failed.
- **A question must never be done by accident.** `Acting` hands out `asked` with the person, a route that also does other things (making an account, declining) refuses it (`Asked::not_here`, 400 `no_dry_run`), and one that finds nothing to change answers with an empty list (`Asked::nothing`). `share_by_token::asking_first_writes_nothing_and_says_what_doing_it_does` goes over the routes: asks, does it, compares; `openapi::every_write_open_to_sharing_can_be_asked_first` finds a route opened to `tunnels:share` that does not know the question, also one that changes nobody's access (making an empty group did just that).
- A server from before this ignores `dry_run` and makes the change. The web ships with its server and does not check; a client that is installed on its own (the CLI) asks only where it knows the server can, by `tunnels:share` among the scopes it offers.
- A question leaves no `token_call` in the tunnel's log, refused or not (`Acting` notes it in the call, `extractor::only_asks`: only a route that takes `Acting` knows the question); the call log has the request, its route marked `?dry_run=true`.

## Telling the person whose account did it

Every change of who can use a tunnel made with a token, `telepy login` or an app sends its owner `share.by_credential`: which sign-in (the CLI's and an app's with its number, the one the web's lists show), and who got what (three entries, then a number). An entry is one stretch (`told::entry`): of how things are to be, the one that holds at the first moment they aren't as they were, from where it begins to its next change. That is one rule on purpose: picked by "where there is more" it left out that somebody has less before that, picked by "what holds now" it told a part that hadn't changed, and with the end of the whole access as its end "ADMIN until Sunday" was said of somebody who is ADMIN until Friday. The group it names is the one that gives it in that first moment, since one stretch can come from several in turn; where what they can do never differs (only the settings of their own share changed) the present stretch is told. Also when they typed the command themselves: someone using their sign-in looks the same, and only they can tell. It is about the account, not a tunnel, so muting a tunnel does not silence it; the person's own switch and an administrator's lock work as for any notice. It comes from the same `list` as the question and the log, and links to the page where that sign-in is revoked. What reaches nobody tells nobody: declining a request, or a change to a group that is shared with no tunnel.

## Ends that come by themselves

`sharing::run_expiry` calls `settle_due` and then sleeps until the next end (`wait_until_due`), 30 seconds at the most: it also catches what an older build or a hand-made edit of the database left out of line. `lines` cannot show these (a timeline already counts the ends), so `overdue` compares the rows instead.

**Between an end and its settling, what one person holds is asked of the model** (`permissions::effective_for` and `allowed_usernames`, through `db/access_world.rs::row_now`): the row in the table has run out, but a group may give what comes next. Reading that as "nothing" cut terminals and revoked tunnel tokens of people who were allowed all along. Lists of many tunnels keep to `db::sharing::live` (a tunnel can be missing from a list for that moment, nothing is cut by it).

## The log

Everyone a change reaches gets a line, people it did not name included, and a knock-on line says whose action caused it (`dave can use "nas" through the group "ops" (admin): alice added them to the group`). Event kinds: `share` (one person), `group_share` (a tunnel and a group), `share_group` (an admin-kept group itself, for the admins), `access_request`. The actor is the person and, unless it was the web, the sign-in: `alice via telepy CLI (natlee-mbp, sign-in 41)`; a name nobody checked, because the CLI signed in with a code, is marked `name not verified`. Deleting a tunnel writes no line per person. **A change to one person that alters nobody's access writes nothing**, except an approved request, which somebody decided. What is done to a group (sharing with it, changing or ending that, its members, deleting it) always has its own line, whether or not it reaches anyone.

## Adding to it

- **A new kind of change**: a variant of `Change`. The compiler then names every place that has to know it: `World::make`, `Scope::of` (which tunnels to read), `rules::managed`, `headlines`. Put a case into the tables of `rules.rs` and `words.rs`, and make sure `samples.rs` has a world where it matters.
- **A new route**: take `Acting(me, actor, asked)`, build the `Change`, `access_change::run(&state, Ask { asked, ..Ask::new(actor, vec![change]) }).await?`. `Stopped` turns into the right answer by itself, a question's included. What the route does besides (its own notices, other writes) comes after `run`, which returns only for the real thing. A route that tells the person in words of its own names them in `ask.told`, or they hear it twice.
- **A new reason people differ** (something else that decides who may use a tunnel) belongs in `World`, or none of the above sees it.
- **A new place that keeps ids of login accounts**: two accounts of one name become one when whoever registered the other loses the tunnel, and every id written down has to follow. In `World` that happens by itself; a JSON list in another table goes into `LISTS` of `db/access_world.rs`. (Names need nothing: `telepy_key_group_grant.accounts`.)

**Tests.** First the unit tests of `access_change::` and `access_world::` (about 15 seconds; the worlds they share are in `access_change/samples.rs`, and the tables in `rules.rs` and `apply.rs` go over every kind of change in every one of them), then `who_gets_what::`, `share_by_token::` (tokens, sign-ins and apps; asking first; the notice), `group_shares::`, `access_requests::`, `timed_sharing::` and `access_loss::` of the integration tests. Two of `who_gets_what::` are meant to be added to: `every_route_that_gives_access_is_covered` is a list of the routes, each tried from the web, an API token and a CLI sign-in (a new route that can give somebody more is a line there); `the_log_says_whose_change_reached_the_people_in_a_group` has the sentences.

## What the web says beforehand

- **Every change a person makes to a share asks first** (`lib/shareChange.ts::carryOut`, its screen `components/tunnels/ShareChange.tsx::useShareChange`): the same request with `dry_run=true`. The list is shown, and asked about, only when somebody the change does not name changes too, the person making it does, or a tunnel token ends (`lib/alsoReached.ts::worthAsking`); stopping a share and "Leave tunnel" always ask. What would be refused whatever the person answers is not asked about: the refusal says why. Three refusals are what the asking settles, so they are asked (`lib/alsoReached.ts::SETTLED_BY_ASKING`): `step_up_required`, `back_to_group` and `cannot_keep`. **One change, one question**: what asks in words of its own (`always`, `question`) gets the list into the same dialog, never a second one after it, and going on to leave the tunnel once its group is left asks again only when that reaches somebody else. Which changes reach others is never written down in the web: lowering someone pauses the groups they made, raising them back brings those groups back, and an end does it later. What was shown goes along as `seen`; on 409 `share_changed` the new list goes into the same question and the person decides again, nothing is resent by itself. The share dialog's tabs, approving a request and "Leave tunnel" all go through `make`; so does whatever button comes next, and its component renders the hook's `dialog` always, not only while the button is there: a question nobody can see is never answered, and `make` does nothing until it is. `openQuestion` keeps the other half of that: `answer` (and the hook's `cancel`) goes to the question that is open now, whenever it was handed out.
- `GET /tunnels/shared-users/{id}` gives a manager two answers for each person: `without_own`, what their groups would give without a share of their own now, and `after_end`, what they give once the row is no longer so (null = nothing). They differ when a group's share ends first. On "stop sharing" the dialog shows now → afterwards from `without_own` (`components/tunnels/BackToGroup.tsx`).
- **A row has one timeline** (`answers::outlook`): `expires_at` is the moment there is nothing left, `after_end.from` the moment the row is no longer so (null = right at the end of their own share), and until when it is so is the earlier of the two (`lib/fallback.ts::heldUntil`; the CLI's `Access::while_so`). A `from` later than the end is a gap in which they are out. For a row that comes through groups both are worked out, because the end stored in it is only the latest of the shares behind it: the first of several can be over sooner and leave less, and all of it is over once whoever made the group stops managing the tunnel. What follows a share of their own is the first stretch with anything in it (`after_end`), not the one that gives most: `moment` answers whether taking it back gives more, and with its answer the list said "back from the evening on" of somebody who gets in all along. The dialog says what is left under the end date (`afterEndText`), and turning access through a group into settings of their own takes the same moment along as the end (`ownShareBody`): without it "ADMIN until 11" became ADMIN for good. Only managers get this; everybody else gets the end as it is stored.
- What that dialog says someone goes by at once comes from the list just asked for (`goesBackTo`), so it belongs to the same `seen`; only a group that takes over later with as much as before comes from the shared list, since nothing changes then. `back_to_group=true` goes out only when it said "more than now" (`lib/fallback.ts::unshareQuery`).
- **The dialog is for everyone who manages the tunnel**, the owner and ADMIN alike. What one's own access rests on is only to look at: one's own row (`lib/sharedUsers.ts::sharedUserActions`) and, on the Groups tab, the group share it comes from (`ownGroupShare`). An ADMIN who changed either could not change it back, and giving one's own access up is "Leave tunnel", which says what is left. One step further away, taking ADMIN from the person who made that group pauses its share and one's own access goes with it: the question says so before it is done. Someone who has the tunnel only through a group (`throughGroup`) has no share to end: "Leave tunnel" then asks about leaving that group, or, for one admins keep, says who can take them out.
- Leaving that would give more opens `components/tunnels/LeaveRefusedDialog.tsx`: a group someone made can be left right there, and the tunnel is left after it.
- Before a group's members change, `components/groups/ImpactConfirm.tsx` lists who gains and who loses a tunnel and, under "Access changes" (`changed`), whose level or accounts differ on one they keep.
- `lib/fallback.ts` reads these answers and writes "View, accounts pi" the same way in all three (tested).
