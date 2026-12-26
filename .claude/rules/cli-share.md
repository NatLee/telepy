---
paths:
  - "src/cli/src/cmd/share/**"
  - "src/cli/src/cli_def/share.rs"
  - "src/cli/locales/share.json"
  - "src/cli/tests/share.rs"
---

# `telepy share`: who can use a tunnel, from the terminal

A part of `cli.md`, which loads with every file of its area and lists the other parts.

Covers: `telepy share ls` / `add` / `edit` / `rm`: what is asked and when, the settings page, telling who else changes, scripts, servers that don't know it yet.

Where the code is: the head of `src/cli/src/cmd/share/mod.rs` lists its files. The server's side (who gets what, `dry_run`, `seen`, tunnels that ask to confirm, the log) is `access-change.md`; what `tunnels:share` opens is **Sharing with a token** in `docs/cli-tokens.md`. The menus themselves are `cli-picker.md`.

The owner approved the whole flow on 2026-12-24. These are the rules it follows.

## The server knows, the CLI asks

**Who else changes, which tokens end, how many keys go: never worked out here.** `change.rs` sends the same request with `dry_run=true`, shows what comes back, and then sends it with that answer's `seen` and the `state` of the lists it spoke from. The one thing worked out here is an early word on the page ("this gives more than now", on a tunnel that asks to confirm), which looks at every moment and counts what a group gives afterwards on both sides, as the server does (`Access::exceeds`); the server still decides.

**A sentence is made only from lists and an answer of the same state** (`Told::speaks_of`; what the mark is: **Asking first** in `access-change.md`). When the marks differ, when the server answers 409 `share_changed`, and when it won't take the request at all, everything is read again and starts over from the new lists (`rounds`; four times at most, then it gives up having done nothing): each check, each sentence and the request itself are worked out anew, never mended. A refusal counts only once the lists are as they were and the same would be sent again (`Making::look`), or somebody would be told about a request that no longer makes sense. Making something with it keeps to the same person and tunnel by number (`Tunnel::still`, `Reading::again`).

**What was said is remembered as a whole** (`Statement`: the one who is named, the others, the moments, the tokens to keep). When a later round comes to the same words, nobody is asked twice; otherwise all of it is told and asked again, under a heading that says why (`Stale`). Having nothing to ask about counts as said too, so a change elsewhere that makes no difference stops nobody. Before this, three reviews in a row found one more case in which two pieces read at different moments were compared one by one. So **something new that is said goes into `Statement`**, and nothing else has to be thought of.

**A dry run must never reach a server that doesn't know it**: that server ignores the unknown `dry_run` in the address and shares at once. So `ready` looks for `tunnels:share` in what the sign-in holds before anything is sent (one release brought both), and an answer without `dry_run: true` stops the command and says the change was made.

**`ready` comes before the first menu.** A sign-in without the permission is told so, or signed in again on a terminal, before anybody picks anything (not with `--yes`, which means nobody has to step in). Left unticked on the approval page = which one to tick, and the end; the browser isn't opened twice. What is said instead goes by where the sign-in came from (`Lack::said`): a token that was given beats a stored one, so it has to be replaced where it was given, and any token needs `tunnels:read` as well. What the new sign-in has to be told by hand, because the approval page cannot know which computer it is for (the tunnels this one is limited to, permissions ticked before), is listed here, and in the errors of a script as well (`Held::to_keep`). **It goes on only as the same person** (`allowed::again`, by number; `rm` and `proxy` of the tunnel commands too): the browser may be signed in as somebody else, and the change would be made in their name.

**What a change came to is the server's answer, not what was sent**: after `edit` the sentence is made from the answer (`edit::written`; the answer says a raised permission since the release that brought `share`). Of a group it is the share in the answer that says whether it counts and how many go by settings of their own (`Who::after`): v2.52.0's choices know neither. With a group's share gone, the others that still let somebody in are the ones the answer calls active: whoever made one of them may have managed the tunnel only through the one that went (`rm.rs::still`).

## Each thing is asked at most once

- Typed in full and nobody else changes: done, no question. Naming a group names the people in it.
- **The settings page is the question.** Its last lines say the result in words, and Enter agrees to that. Those words are made from the words of the command that would run (`Giving::says`), not from the page's state, so what is said and what is run cannot differ. Enter agrees to what the page said (`page.rs::statement` → `Making::shown`), and what is then done is worked out from the lists as they are by then. It asks only when that comes to something else, or when part of the result had no room in the window, and begins with how things are now and how they would be (`Giving::now_and_then`): the one named is on none of the lists of others, and "somebody changed this" with nothing to see is no question. The moments a page tells are not compared (`Statement::exactly` is None): "for 1 hour from when you press Enter" is another moment by the time it is sent. What somebody else has done by then is never undone by a page that didn't know: the same change already made = nothing to change, shared or taken back meanwhile = it says so and stops.
- Asked, with No as the default: a pick from a menu that no page follows (`rm`), others who change along, tokens that end, somebody who still gets in through a group. What the question told isn't repeated in the result. The line to type for what was picked is printed along with the question, by lists that are the latest: what the menu showed may be gone by the time something is chosen, and then that line would be wrong.
- **A script is never asked.** It stops with exit code 2 and the same list, and says which flag agrees. `--yes` = do what is listed. **`--yes` does not cover somebody who still gets in through a group**, whether with more or with less than before: scripts tend to add it everywhere, and "removed" would be read as "out". That takes `--back-to-group`.
- `--token` and `TELEPY_TOKEN` make it a script on a terminal too; a token stored by `telepy login --with-token` belongs to the person there.
- **A token that was to be kept and can't be stops the change**, with `--yes` too: the server does nothing and answers 409 `cannot_keep`, and the CLI names the tokens and says why. v2.52.0 has no such answer, only `keep: false` in its list: there a person is told and asked and a script without `--yes` stops, and with `--yes` the token ends as it used to. One case it gets wrong itself: when the one who keeps the token stops being an ADMIN by the same change it answers `keep: true` and revokes the token right after, so the CLI sees that in the list and does nothing (`Told::kept_in_vain`).

## Saying what is given

- **Which accounts always has to be said** (`--account`, `--no-accounts` or `--permission admin`), except on a tunnel that has none yet, where the result says that they only see it: on the web too, creating an account gives it to nobody. The page starts with what the web's dialog starts with.
- ADMIN is every account, those added later included. Naming accounts beside it contradicts itself, and so does naming some for somebody who is an ADMIN without saying `--permission`: exit code 2, nothing is guessed. Coming down from ADMIN, the accounts have to be said again; the list saved from before is shown and ticked, never applied by itself.
- `edit` sends only what was typed or changed on the page, in one `PATCH`. A temporary account that is named again keeps its end; `--permission` ends a permission raised for a while.
- An end is written as a time with this computer's zone (`until.rs`), and `--for` counts from Enter: until then the page says "for 1 hour from when you press Enter", never a time that will be another one by then.
- **What is given isn't what everybody has**: the sentence about a group is followed by who goes on by settings of their own (`direct`, which the server says for a group it isn't shared with yet, too), and by why nothing of it counts now (paused, account disabled), which is said about a group that is only being chosen, too: whether a share with it would count comes with the choices (`active`).
- **Everything that comes later is said with its moment**, and goes by the settings, never by what there is today: a permission raised for a while (without the accounts that have ended by then, and only when the share itself lasts that long), what a group gives once their own ends, who changes along only then. Several groups give together, and which of them is left by then doesn't show in the lists, so then only their names are said.

## Naming people

Only the exact name counts, and a wrong one gets the near ones. A bare name is always a person, so nobody can register an account called like a group and have scripts share with it; a group is `group:<name>`. Where a name doesn't tell who it is, has blanks that can't be seen, or would be read as something else by a shell, the number is used (`user-id:7`, `group-id:12`), also in the commands that are printed: no character that a shell changes even inside quotes stands in them. The tunnel goes into every printed command, whole lines and those inside a sentence alike, as `tunnel()` takes it (`as_taken`; the rule is in `cli-picker.md`, **Commands that change a tunnel**): `tunnel()` refuses a name that is another one's id, so that one is written by its number, and one that can't be written at all is `<tunnel>`, a gap to fill, since its bare name would act on another tunnel. **A command for later has to reach the same server** (`choose::telepy`): `--server` and the token option stand in it when they were typed for this run or the stored sign-in is for another server; without them, sharing something again would do it on the wrong Telepy. What was typed is what the argument parser says (`cli_def::on_the_line`), never a search through the words: another option's value can look just like `--token-file=…`, and a token's name is somebody else's choice.

**Two groups of one name are told apart wherever they show** (`Who::twin`): with their number, and in a menu with whose they are; also where a person comes in through one (`Who::through`). Which group lets somebody in goes by its number and its members, never by its name (`People::lets_in`).

`nas@pi` is refused, because the account here is what somebody else gets.

## Listing

**What wasn't read is not known, never none** (`list.rs`). An answer without its list in it wasn't read either (`listed`). A tunnel whose lists didn't all arrive stays in the table: the tunnel list itself says who can use it and how, the rest is `?` (`null` in `--json`, where `null` accounts mean the end isn't known either), one line on stderr names those tunnels, and the exit code is 0. With only one tunnel asked for it is an error. With the groups unread, `?` stands behind the names that are known too, and a tunnel without any is one nobody else can use *now*, not one that is shared with nobody: a group that has no members yet, or is paused, shows in no other list. Without `tunnels:share` the same columns are missing in every row, so for people they are left out and one sentence says why. Looking for a group (`--who group:…`) is an error then: the groups are what the permission opens, and "not shared with it" would be a guess. A name that is on none of the lists is looked up, so that a mistyped one doesn't read as "none": when that fails it is an error too, and without the permission the answer says that it couldn't be checked. The owner is on no list of people it is shared with and can use it all the same: `--who` gives them a row of their own.

**Until when a row is so** is the earlier of its end and the moment what is behind it changes (`Access::while_so`: `after_end.from`, see `access-change.md`), and what is left then stands in the same cell; when nothing gives access for a while in between, that is said with both moments (`gap`).

A tunnel nobody can be taken off is grey in the menus of `edit` and `rm`: shared with no person and with no group (`shared_with_count`, `shared_group_count`). An older server doesn't send the second number, and then nothing is grey: a group nobody is in yet shows in no list of people.

## Taking back

`rm` says what a person would otherwise find out later: who loses it along with them, tokens they made (ticked on a terminal; the kept ones become yours), that people they shared with keep it, and what a group still gives, or gives again from some moment on (`Left::from`, which takes `--back-to-group` just the same), with every group they are in that gives them this tunnel, since with one gone the next still lets them in. Afterwards: how to share it again as it was (without what was only for a while), and how many of their keys on the device don't come back with that. `device_keys_removed` comes from the server, because a token may not read the device's key list; v2.52.0 doesn't send it, and then no number is said. It counts the keys of people who are out; accounts somebody lost while they still get in are told apart from it when the device is offline.

## Tests

- Unit tests sit in each file; the question and the result are whole texts in tables (`what_is_asked_before_a_share_is_taken_back`, `what_is_said_once_a_share_is_taken_back`). `every_combination_reads_back` (`page.rs`) runs every setting of the page through the real argument parser.
- `cargo test --test share` runs the built `telepy` in a pseudo-terminal against a real server; its `somebody_a_tunnel_is_shared_with_gets_in_until_it_is_taken_back` goes all the way to a device with the real ssh, and `a_page_counts_only_while_things_are_as_it_says` changes things behind an open page. `tests/picker.rs`: `an_older_server_says_that_sharing_is_not_there_yet`.
- The examples' output is from real runs (`tests/samples.rs`).
