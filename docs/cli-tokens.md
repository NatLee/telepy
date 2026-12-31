# Personal API tokens, scripts and the call log

<p align="center"><b>English</b> | <a href="./cli-tokens.zh-TW.md">繁體中文</a> | <a href="./cli-tokens.ja.md">日本語</a></p>

How personal API tokens and tunnel tokens work, how scripts, CI and other clients use them, and the log of the calls they make. Installing and signing in are in the [CLI guide](cli.md); the commands themselves are in [Everyday commands](cli-commands.md) and the [command reference](cli-reference.md).

## Tokens and scopes

### Four ways in, four keys

![Four ways in: revoking one lane leaves the others working](images/en/ways-in.gif)

```
 this browser ───────────────── web sign-in session ─────────────────────┐
                                                                         │
 scripts / CI ───────────────── API token (scopes · tunnels · expiry) ───┤
                                                                         │
 telepy on your computer ────── CLI sign-in (OAuth, one per computer) ───├──▶ Telepy ──── SSH through the tunnel ───▶ your devices
                                                                         │
 an MCP app ─────────────────── OAuth grant (you approved this app) ─────┘

 Revoke the API token:
 scripts / CI ─────────────✂── (refused at once; its open exec sessions close)
 this browser, CLI sign-ins, MCP apps ── keep working
```

The live version of this picture is behind the **Four ways in** button on the API page. Its **What if I…** switch shows that revoking a token, signing a CLI out, disconnecting an app or signing out of the web each cuts only its own lane. Each token has its own version under **Your tokens → How it works**.

### What a token can and can't do

- **A token is you.** Your tunnels, the accounts you may use on them, the feature switches an admin set for you and command rules all apply. It never gets more than you have.
- **It can't manage your account behind your back.** It can't sign in to the web, create more tokens or add passkeys. It can change your password and two-step sign-in (`telepy password`, `telepy mfa`), but every such change carries, in the same request, the proof the web app would ask for: the current password, a code, or for the first second factor the account password. Only the REST routes on an allow-list are open to it, each needing one scope. The **What a token can call** tab is built from that same list (`GET /api/auth/tokens/routes`), so it can't disagree with the server.
- **It can't manage other people's accounts.** The administrators' account commands (`telepy admin users`) refuse every token, an administrator's included: they take the browser sign-in of `telepy login` only, with a code for every change ([Administrators: accounts from the terminal](cli.md#administrators-accounts-from-the-terminal)).
- **It can't add SSH keys.** It can read your key list and put a key you already added on a device's list (with `ssh:exec`), but adding a key happens in the web: `telepy keys add` opens it for you.
- **Step-up tunnels refuse it.** Tunnels that ask you to confirm it's you refuse tokens, exactly like MCP agents. With `tunnels:share`, a token can still take someone's access to such a tunnel away. Giving anyone more answers 403 `step_up_refused`, with a link to the page where you can do it.
- **You choose when it expires.** Pick a number of days, a date, or **Never**. A token that never expires works until someone revokes it, so the dialog asks you to confirm that, the list keeps it marked, and Telepy tells you once when it has gone unused for 90 days (it does not revoke it for you). Admins have two site settings for this: **Personal API tokens may never expire** (on by default; off = every new personal token needs a date) and **API token lifetime (days)** (new tokens must then expire within that many days, and **Never** is gone whatever the switch says). Tokens that already exist are not changed. Revoking takes effect at once.
- **Admins can switch it off.** Admins can turn the **API tokens** feature off for everyone, a role or one person (**Admin → Users & access → Feature permissions**), and that person's tokens stop working. Other features turned off for you (web terminal, file manager, …) are refused to your tokens too, with 403 `feature_disabled`. With **Share tunnels** off, a token with `tunnels:share` can still take back what you gave.
- **A disabled account suspends it.** If an admin disables your account, your tokens and CLI sign-ins are suspended, not revoked. They are refused while the account is off and work again once it is enabled.

### Scopes

| Scope | Where it happens | Lets the token | CLI commands |
| --- | --- | --- | --- |
| `tunnels:read` | in Telepy; for the check before `ssh`, Telepy itself looks at a key file on the device | list tunnels, status, uptime, accounts, the generated ssh config, live sessions | `ls`, `status`, `ssh`, `scp`, `sftp`, `config install`, `config update`, `sessions`, `lan ls`, `share ls` |
| `ssh:exec` | a shell on the device | open exec sessions and run commands (command rules apply), read recordings and snippets | `exec`, `run`, `recordings`, `snippets` |
| `ssh:files` | SFTP on the device | every SFTP operation | `cp` |
| `network:scan` | from the device to its network | LAN scans (MCP `lan_scan`, the scan REST route) | — |
| `browser:use` | a browser in Telepy, online through the device | scripted browsers through a device: the MCP browser tools and `/api/browser/sessions*` | `browse` |
| `proxy:use` | from the device onwards, no shell | connections that leave from the device to any `host:port` it can reach (`/ws/proxy/`, the proxy address) | `proxy`, `vpn` |
| `tunnels:join` | in Telepy only | make, check and cancel one-time join and rejoin commands (a machine that runs one joins your account). A browser sign-in gets it only when you tick it on the approval page | `join`, `rejoin` |
| `tunnels:share` | in Telepy only | see and change who can use the tunnels you own or administer: share with people and groups, answer access requests, edit your own groups. Never part of another scope: a sign-in or a token gets it only when you tick it, and the page asks you to confirm first | `share add`, `share edit`, `share rm`, `share requests`, `share approve`, `share decline`, `share group` |
| `tunnels:delete` | in Telepy, and on the device while it is cleaned | delete tunnels you own or administer, for good, with the check before it. Never part of another scope: a sign-in or a token gets it only when you tick it, and the page asks you to confirm first | `rm` |
| `tunnels:manage` | in Telepy only | create / change tunnels, labels, LAN hosts, end sessions, and everything `tunnels:join` does, but neither sharing nor deleting a tunnel (tokens only) | `sessions end`, `lan add` / `rm` |

With every scope except `tunnels:read`, `tunnels:join`, `tunnels:share` and `tunnels:manage`, the token logs in to the device as one of the tunnel's accounts, and only `ssh:exec` opens a shell there. The web shows each scope's code next to its name wherever you grant one.

`tunnels:read` covers the LAN hosts behind a device too (`telepy lan ls`, `GET /api/reverse/lan/topology`).

`ssh`, `scp` and `sftp` only need `tunnels:read`. Telepy hands over the ssh config, and from there your system's OpenSSH logs in with your personal SSH key through the gateway. For the check that comes first (the same as `telepy keys check`), Telepy itself looks at that account's key file on the device when it has to; the token gets the answer, not the file. A key Telepy had put there and no longer finds is put back.

### Sharing with a token

`tunnels:share` lets a token decide who else gets in, so it is given on its own: you tick it and confirm. No other scope contains it, `tunnels:manage` included. Tokens that already had `tunnels:manage` when your server learned this scope were given it then, because they could share before; new ones are not.

- **What it opens**: everything about who can use the tunnels you own or administer. Share with people and groups, change or stop a share, answer access requests, edit the groups you made. A token limited to some tunnels can't change your groups, because a group can reach other tunnels too. Renaming an account that somebody you shared with uses needs it as well.
- **What may use it**: `telepy login` through the browser and your personal tokens. A [sign-in with a code](cli.md#sign-in-with-a-code) can't get it. MCP apps you approved in the browser can't call these routes, even with the scope: they have [tools of their own](mcp.md#share-tunnels-tunnelsshare), which do less. An app you hand a personal token to can, because the token can.
- **Revoking the token doesn't undo what it shared.** The people it let in stay in until you stop those shares, one by one.
- **You are told.** Every change of sharing made with your account outside the web sends you a notice: which token or sign-in it was, and who got what. If a script does this every night, turn off **Sharing changed outside the web** under **Preferences → Notifications**.

To see what a change would do before making it, add `dry_run=true`. Nothing is written, and the answer lists everyone it reaches, including people you didn't name:

```sh
url="https://telepy.example.com/tunnels/unshare/$TUNNEL_ID/$USER_ID"
curl -X DELETE -H "Authorization: Bearer $TELEPY_TOKEN" "$url?dry_run=true"
# {"dry_run": true, "seen": "9f2c41d07a5be836", "changes": [{"person": …, "before": …, "after": …}], "tokens": [], "refused": null}
curl -X DELETE -H "Authorization: Bearer $TELEPY_TOKEN" "$url?seen=9f2c41d07a5be836"
```

Sending `seen` back means "do exactly what you showed me": if the list would read differently by now, the answer is 409 `share_changed` with the new list, and nothing is done. Without it the change is made right away. A script that starts from the list of people can send back the `state` that came with `GET /tunnels/shared-users/$TUNNEL_ID`, instead of `seen` or next to it. That one stands for the tunnel's whole sharing: anything changed there since it was read gives the same 409, even something this change has nothing to do with. `refused` holds the reason when the change would not go through.

`PATCH /tunnels/share/$TUNNEL_ID/$USER_ID` changes a share in one go: `permission_type`, `allowed_target_username_ids`, `expires_at`. What you leave out stays as it is.

### Tunnel tokens

A personal token is you. That's the wrong fit for a build server or a nightly job: it sees every tunnel you can use, and it stops the day your account does. A **tunnel token** belongs to one tunnel instead. (Earlier versions called it a machine token, and the API paths still do: `…/machine-tokens`.)

Create one on the tunnel's page: **Access → Tunnel tokens → New tunnel token**. Only the tunnel's owner and people with Admin on it can.

- **One tunnel.** It sees and reaches that tunnel only. Sharing, groups and roles don't apply to it.
- **One account.** You pick the account on the device when you create it; it can't log in as any other. If that account is later removed from the tunnel, the token can't log in at all.
- **It always sees its tunnel.** `tunnels:read` is part of every tunnel token: without it nothing else works.
- **No managing.** It can't carry `tunnels:manage`, `tunnels:join`, `tunnels:share` or `tunnels:delete`: no key changes, sharing, deleting, new tokens, or join commands. `browser:use` and `proxy:use` are available but reach past the device, so the dialog says so when you tick them. With `proxy:use` you can also hold it to a list of destinations: see [Keeping a device to one destination](proxy.md#keeping-a-device-to-one-destination).
- **No network scans.** Scans need the tunnel's owner or an Admin, which a token never is, so it can't carry `network:scan`. With `ssh:exec` it can still run a scanner on the device itself, and the command rules apply as usual.
- **No MCP.** `/mcp` refuses tunnel tokens. An MCP app is approved by a person who signs in, through OAuth (see [mcp.md](mcp.md)); unattended systems use `telepy` or the REST API.
- **Nobody's account.** It keeps working when the person who made it leaves or is disabled. It's revoked when the tunnel is deleted, and whoever manages the tunnel can revoke it at any time.
- **Step-up tunnels take none.** A system nobody sits at has no second factor.
- **Who made it matters once.** One the owner made doesn't care what happens to the owner's account. One an Admin sharee made stops working when that person loses Admin, leaves the share or is disabled. Whoever takes Admin away can tick the ones to keep, and the owner looks after those from then on.
- **Expiry** works as for personal tokens, with its own site switch: **Tunnel tokens may never expire** (on by default).
- **Admins** decide who may create them with the **Tunnel tokens** feature. Turned off for everyone, every tunnel token stops working.

The external system uses the same `telepy` as everyone else:

```bash
export TELEPY_URL=https://telepy.example.com
export TELEPY_TOKEN=tpt_…
telepy whoami                      # tunnel token of <tunnel>, logs in as <account>
telepy exec -- uptime              # the tunnel name may be left out: it sees only its own
telepy cp ./release.tar.gz :/tmp/  # :path = its tunnel
telepy vpn 10.0.5.0/24             # with proxy:use
```

The tunnel name can be left out of `exec`, `status`, `run`, `proxy` and `vpn`, and `cp` takes `:path`, because a tunnel token sees only its own tunnel (the same works for anyone who can use just one).

`telepy ssh`, `scp`, `sftp`, `rsync` and `forward` go over SSH with a personal SSH key, which a tunnel token doesn't have. They say so and point at `exec`, `cp`, `proxy` and `vpn`. `telepy vpn` does work: it goes through Telepy's device proxy by itself (see **Without an SSH key** under [A whole network (VPN)](cli-vpn.md#a-whole-network-vpn)), so give the token `proxy:use`.

Everything a tunnel token does is recorded: creating and revoking it on the tunnel's log, every request under **Calls** on its row, commands and files in **AI activity**.

To see them all at once, open the **API** page: **Tunnel tokens** lists the ones on every tunnel you own or administer, and **Activity** shows their calls next to your own (pick one under **Token or sign-in** to see only its calls).

## Scripts, CI and other clients

### In CI

Create a token on the API page (**Your tokens → New token**) with the scopes the job needs. Then set two variables instead of signing in:

```sh
export TELEPY_URL=https://telepy.example.com
export TELEPY_TOKEN=tpt_…
telepy exec --label env=prod -- uptime
```

`--server` and `--token` do the same per command. Nothing is stored on the runner, and with `CI` set the CLI doesn't look for updates.

A token kept in a file (a Docker or Kubernetes secret, say) goes in with `--token-file /run/secrets/telepy` or `TELEPY_TOKEN_FILE`; a trailing newline is fine. To store it on a machine without it landing in the shell history, pipe it in: `telepy login https://telepy.example.com --with-token - < token.txt`. When the token ends within seven days, every run says so once on stderr (stdout stays as scripts expect), so the CI log warns you before it breaks.

### With curl

```sh
curl -H "Authorization: Bearer $TELEPY_TOKEN" https://telepy.example.com/api/reverse/server/dashboard
```

The **What a token can call** tab gives a `curl` for every endpoint, with the base URL filled in and the secret as `$TELEPY_TOKEN`. Export it once: the page never shows a real secret again. Path variables are shell variables too (`$TUNNEL_ID`, `$ID`, `$HOST_ID`).

### In an MCP client

```json
{ "mcpServers": { "telepy": { "url": "https://telepy.example.com/mcp", "headers": { "Authorization": "Bearer tpt_…" } } } }
```

On `/mcp` a token works like an OAuth app's token, with the same tools, scopes and tunnel limit. That holds as long as both the **API tokens** and the **MCP apps** features are on for you. See [mcp.md](mcp.md) for the tools.

## The call log

Every REST request made with a personal API token or with the CLI's browser sign-in is logged, reads included. So is every MCP tool call made with a personal token; the tool calls of MCP apps are already in the AI activity log.

Refused requests are logged as well: `token_route`, `token_scope`, and `404` for tunnels outside the token's list.

Each row holds the time, the person, the token or app, the method and **route template** (never the query string; a request that only asked is marked `?dry_run=true`), the tunnel, status, duration and IP. MCP rows read `MCP <tool>`, with status 200, or 400 plus the start of the error when the tool returned one.

### In the web

- **API → Activity** shows your own calls, day by day. Filter by token or CLI sign-in (the **Calls** button on either jumps here), by status (OK / 4xx / 5xx), by method, or search.
- **Your tokens** shows each token's calls in the last 24 h and 7 days, its errors and its total. The total (`call_count`) keeps counting after old log rows are gone.
- Admins see everyone's calls in the admin section under **Site activity → API activity**, with a filter by person. The Manage-user dialog links there.

Scripts can read the same list: `GET /api/auth/tokens/calls?scope=mine|all&token_id=&grant_id=&user_id=&username=&status=&method=&limit=&before=`.

### In the terminal

```sh
telepy api tokens                          # your tokens: scopes, expiry, last use, calls 24 h / 7 d, errors
telepy api activity                        # the last 50 calls made with your tokens and CLI sign-ins
telepy api activity --api-token ci --status 4xx --since 2h
telepy api activity --method DELETE --limit 200 --json
telepy api activity --follow               # like tail -f: new calls every 2 s, Ctrl+C stops
telepy api activity --all --user bob       # admins: everyone's, or one person's
```

`telepy api activity` prints the list newest first: the time in your local zone, token or app, method, route, tunnel, status, duration and IP. Its filters:

- `--api-token <name|id|prefix>`: one token's calls. The global `--token` is already the sign-in override, hence the different name.
- `--status ok|4xx|5xx|error` and `--method GET…|MCP`.
- `--since 30m|2h|7d|<RFC 3339>`.
- `--limit N`: 50 by default, at most 1000. Older pages are fetched with `before`.
- `--all` / `--user <name|id>`: the admin view. Anyone else gets "Only admins can see other people's API activity".
- `--follow`: prints the recent calls oldest first, then each new one as it arrives (every 2 s; with `--json`, one object per line). Its own polling is left out, so it doesn't spend the afternoon watching itself.

`telepy api tokens` lists your tokens with the same per-token summary. Tokens and the CLI's browser sign-in may read these two endpoints (`GET /api/auth/tokens`, `GET /api/auth/tokens/calls`) without any extra scope. Creating and revoking tokens stays in the web.

### What else is recorded, and for how long

- Writes made with a token (sharing, labels, LAN hosts, ending sessions…) also leave a `token_call` entry in the tunnel's **Logs**. A `dry_run` writes nothing, so it leaves none.
- Log rows are written in batches in the background. If the queue is full, calls are dropped and counted; requests never wait.
- Every call keeps its own row and time; calls are never merged. Rows are kept for 90 days and go with a deleted user.
- Each token or sign-in keeps its latest 20,000 rows (a site setting), so a busy one (a tunnel token polling every second) only pushes out its own old rows, never anyone else's. Its oldest successful reads go first; failures and changes stay longest.
- Counts don't depend on those rows: **Call volume** above the activity list, and the per-token summaries, read hourly counts kept for 400 days. Pick a period (24 h to 90 days) to see calls and failures over time and the most-called routes.
- An administrator sets the three limits under **Site settings → Registration & keys**: rows per token, rows on the whole site, and days of hourly counts. A token at its own limit loses only its own oldest rows, and the activity page says how far its detail goes back. If the whole site reaches its limit, the oldest rows go whoever they belong to, and **All API activity** warns administrators so they can raise it.
- The call log is not hash-chained: it is high-volume, and deleting one person's rows would break a chain. The `token_call` events in **Logs** are chained.
