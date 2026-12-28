---
paths:
  - "src/backend-api/src/gateway/kinds.rs"
  - "src/backend-api/src/app.rs"
  - "src/backend-api/src/api/**"
  - "src/backend-api/src/access_change/**"
  - "src/backend-api/src/scim/api.rs"
  - "src/backend-api/src/command_rules/told.rs"
  - "src/backend-api/tests/admin_log.rs"
  - "src/frontend/src/lib/gatewayLogs*.ts"
---

# Logs and the audit trail — what people change leaves a line

Covers: Which changes the audit log tells of, how a line is worded, the guard over the routes, adding a kind.

- **What people change leaves a line (`app::ON_THE_RECORD`; test `tests/admin_log.rs`, whose wording is the specification):** whoever changes the whole site, somebody else's account or a way into an account leaves one line: who and by what way in, to whom, and what changed (`nat changed the site settings: Allow registration off → on`). Until then making somebody an administrator, or changing a site setting, left nothing at all.
  - **Nothing changed, no line.** The write itself answers whether it changed anything (`db::users::set_superuser`, `db::features::set_grant`, `db::settings::save`, … compare in the statement or inside the transaction), never a copy read beforehand. What is compared is the values, not how the line writes them (`util::{from_to, came_and_went}` take both): two groups called `night "shift"` and `night 'shift'` read the same, and changing one for the other is a change. Pressing Save twice is one line, and so is a thing two administrators delete at the same moment (`one_thing_deleted_twice_at_once_is_told_once`). What the line needs besides (names, owners) is read before the write: looked up afterwards, a failure would leave the change without its line.
  - **Who it was is an `Actor`** (`access_change/actor.rs`; a handler takes `Doer(user, actor)`), and its `Display` is the only way to write it: `nat`, `bob via API token "ci"`, `bob via telepy CLI (mbp, sign-in 4)`, `company directory sync ("Corp")`, `telepy-server (command line)`, `Telepy itself`. An account may be called Telepy or telepy-server, but no name has a space in it: a label that stands for no person always has one. The same for whom a line is about: `every account`, not `everyone`.
  - **What has a line of its own is not told again in the line about its cause:** a share, a tunnel token, a key taken off a device, `token_call`. The line about disabling somebody says what ended on the spot (browsers, sessions), no more.
  - **Never written:** the text of a command, a description, a variable's value, a key, a token, a code, a link; of an address only its origin (`util::origin_only`, for the path and the query may carry a key). They are said to have changed (`changed: note`, `a new client secret`).
  - **The words are shared** (`util.rs`): `from_to` (`name "a" → "b"`), `came_and_went` (`added x; removed y`), `switched` (turned on / off / changed), `listed`, `quoted`, `utc_minutes`; the parts of one change are joined with `; `.
  - Not told, on purpose: what ran out by itself, one's own browsers and preferences, signing in (each account's sign-in history has that), and everything that only looks or checks.
- **The guard, `every_write_leaves_its_line_or_says_why_not`:** each write route of those areas in the API document is really used there and its line seen, or names the test that sees it (`ELSEWHERE`), or has a reason in `SILENT`. A new route has to choose. Two kinds it can't see are looked at in `tests/oidc.rs`: SCIM is not in the API document, and the page a single sign-on comes back to is a GET.
- **Once begun, finished (`app::finished`):** axum drops a handler when its client goes away, so a tab closed at the wrong moment left the change made and the line unwritten (and an account half disabled). Requests under `ON_THE_RECORD` run in a task of their own to the end. Not every request does: an upload, a wait or a scan should stop when nobody listens.
- **A new kind** goes into `gateway/kinds.rs` (`Gateway::event` asserts it in debug builds, so a test that reaches it fails) and gets a badge in `lib/gatewayLogs.ts` with its name in three languages: `gatewayLogs.test.ts` reads the Rust list.
- **People choose names:** `Gateway::event` makes one line of whatever it is given (line breaks, control characters and marks that turn text around become spaces) and cuts it at 4000 characters, so a tunnel or a token can't be named so that the log file shows an event that never happened. Inside a sentence every name but a user's and a tunnel's (their own rules leave no room for a sentence) goes through `util::quoted`, which turns its own `"` into `'`: a role called `ops" and made bob an administrator "` stays one name. What a token, an app or a computer calls itself: `auth::mcp::held`. `names_are_quoted_by_one_function` reads the sources for quotes put there by hand (all of `access_change/{words,headlines}.rs`, and every line that writes to the log). A role and a group may have one name, so a line says which it means (`the role "Ops"`).
- **A command rule is told where it counts (`command_rules/told.rs`, pure + unit tests):** a rule for the whole site is one line without a tunnel, one with a list of tunnels a line in each one's own log, and each log hears only what changed there (added, changed, removed). The same for turning a site-wide rule off on one's own tunnels: the ones where it counts again are told too.
