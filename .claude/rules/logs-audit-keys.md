---
paths:
  - "src/backend-api/src/device_keys/change.rs"
  - "src/backend-api/src/device_keys/told.rs"
  - "src/backend-api/src/api/device_keys.rs"
  - "src/backend-api/src/api/groups.rs"
  - "src/backend-api/src/api/user_keys.rs"
  - "src/backend-api/src/db/device_keys.rs"
  - "src/backend-api/src/db/groups.rs"
  - "src/backend-api/src/db/keys.rs"
  - "src/backend-api/tests/key_log.rs"
---

# Logs and the audit trail — which key is on which device's list

Covers: Changing a device's key list (`KeyChange`), what the tunnel's log says about it, keys changed by hand in the file on the device.

The rules every line follows: `logs-audit-changes.md`. How the wording comes out: `tests/key_log.rs` and the tests in `told.rs` are the specification.

- **A line in that tunnel's own log, kind `device_keys`:** `nat changed the key list of nas: removed bob's key "laptop" (SHA256:…), which is still listed through the key group "work"`. A key is on a list by one or more **ways**: directly, through a key group given to the tunnel, through one given to a tunnel group it is in. What is told is a way that came, went or got other accounts, and a key that is another one now under the same name. Told by the union of the ways, taking a direct entry away from a key that a group still brings would look like nothing. Ways are compared by the groups' ids: two groups may have names that read alike. What one line can't hold goes on in the next (`told.rs::packed`), and one part alone always fits (`ROOM`, `ACCOUNTS`, `WAYS`): a very long run of names ends in `and N more`, and nothing is cut off in the middle.
- **One request is one `KeyChange` (`change.rs`):** a `LoggedChange` (`logs-audit-tunnels.md`) that reads the lists (`db::device_keys::effective_entries`, the rows the panel uses) when it begins and again to commit, and tells what differs. `Of` says which lists: no more than the request can change, since they are read with the write lock held. The functions that write those tables take a `KeyTx`, which only that file can open: a new way to change a list can't forget its line. Who else writes them is named, with the reason, in `a_list_changes_only_in_a_key_change`.
- **The lines are in the same transaction (test `a_change_and_its_lines_are_one_write`):** they come in the order of the changes, no change is there without them, and one that can't be written takes the change back. The request's own line (a key added, changed, removed) goes to `KeyChange::tell` and comes first. Written after the commit, two requests could tell of a key's coming and going in the wrong order. (The text file gets its lines after the commit: two changes of the same moment may stand there the other way round. The table has the order.)
- **Opened first, checked inside:** meanwhile `db.read` reads what is committed, and nobody can change that until this one is done, so whether somebody may do it, and whether the group is still there, is asked about now and not about a moment ago (`what_changed_while_it_waited_counts`). Neither `db.write` nor `Gateway::event` may be used while it is open: both would wait for it, and so does `db::settings::get_solo` when it has to make the row (`user_key_max_days` only reads). What this change wrote itself is read through `KeyTx::conn`.
- **Three answers that stay apart:** whether the write changed anything (`Unchanged`, for the other tabs), which devices to look at (`kick`), and the line. A new end of a key changes what is on the device and is no line here.
- **A new tunnel with its owner's keys:** `came_with` tells, in the transaction that makes the tunnel (the `tell` of `db::tunnels::create_and`). A one-command install is redeemed by the device, so who made the command is kept with the ticket (`Ticket.by`; stored, never in the API's JSON).
- **By hand in the file on the device** (`audit_remove`, `audit_restore`): told as soon as the file is written, from the lines really taken out or put back, before the steps that can still fail. A key Telepy doesn't know is named by its comment, in which a web address goes no further than its host. On Windows an administrator's file is every administrator's, and isn't called one account's.
- **The list goes with the tunnel**, in the transaction that deletes it (`db::tunnels::delete_and`): a delete that stopped half way leaves the tunnel with its list.
- **Not told:** a key's new name or end (`user_key` has those), a list that goes with a share or a tunnel (their lines say why), what the background sync does (it carries out the list), a write to the file that failed at the very end although the file changed.
