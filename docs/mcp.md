# AI tools (MCP)

<p align="center"><b>English</b> | <a href="./mcp.zh-TW.md">繁體中文</a> | <a href="./mcp.ja.md">日本語</a></p>

Telepy is an MCP server. Connect an AI tool that speaks MCP (Claude Code, Claude Desktop / claude.ai, Cursor and others), and it can work on your devices with your own permissions, never more.

An agent can:

- check which tunnels are up and how the devices are doing,
- open an SSH session that closes by itself, and run commands in it,
- drive a TUI through an interactive shell,
- read and write files,
- scan the LAN behind a device,
- open a browser that goes online through a device,
- see and change who else may use your tunnels, if you tick that permission.

You decide on an approval page which of these an app gets, and which tunnels it may touch.

## Connect a client

The MCP endpoint is `https://<your host>/mcp` (Streamable HTTP).

In production, set `PUBLIC_URL` in `.env` (for example `https://telepy.example.com`). The OAuth issuer and the MCP resource both come from it.

Without it, Telepy works them out from each request's `X-Forwarded-Proto` / `X-Forwarded-Host` / `Host` headers.

| Client | Setup |
| --- | --- |
| Claude Code | `claude mcp add --transport http telepy https://telepy.example.com/mcp`, then run `/mcp` in the conversation to finish authorization |
| Claude Desktop / claude.ai | Settings → Connectors → Add custom connector, and enter `https://telepy.example.com/mcp` as the URL |
| Cursor and others | `mcp.json`: `{"mcpServers": {"telepy": {"url": "https://telepy.example.com/mcp"}}}` |

There is no token to paste. The client's first call gets a 401, the client takes the hint, and it runs the sign-in described in [Approve the app](#approve-the-app) by itself.

Not sure which URL to enter? Open **AI → MCP** in the sidebar. It shows the exact endpoint (it follows `PUBLIC_URL`), copy-ready settings for the three clients above, what each permission unlocks, when sessions close, and your connected MCP apps.

### No browser? Use an API token

Agents and CI jobs that can't open a browser can send a personal API token (`tpt_…`) as a Bearer token instead. Create one on the **API** page in the sidebar:

```json
{"mcpServers": {"telepy": {"url": "https://telepy.example.com/mcp", "headers": {"Authorization": "Bearer tpt_…"}}}}
```

- On `/mcp` a token gets the same tools, scopes and tunnel limits as an OAuth app.
- The person needs both the **API tokens** and the **MCP apps** features turned on.
- Its sessions, shells and browsers belong to that token alone. In the audit, the app is called `API token "<name>"`.
- Each tool call also shows up under **Activity** on the API page, as `MCP <tool>` with status 200, or 400 when the tool returned an error.
- Revoking the token closes its open sessions at once.
- Tunnel tokens don't work here. `/mcp` answers 401 and points the client at OAuth: an MCP app is approved by a person who signs in. A tunnel token is for unattended systems using `telepy` or REST; see [Tunnel tokens](cli-tokens.md#tunnel-tokens).

## Approve the app

The first time a client connects, your browser opens Telepy's approval page.

If you aren't signed in, you get a sign-in page first. It deliberately looks different from the normal one, and it already shows which app is asking, where it will send you back to and what it wants. You can cancel right there, before signing in.

On the approval page you:

- check the app's name and the address it returns to,
- check which account you're signed in as (**Not you?** → **Switch account**),
- tick the permissions (scopes) the app gets, and untick any you don't want,
- allow all your tunnels, or only some,
- optionally **Replace the earlier connection** of the same app. The old one is revoked as soon as the client has picked up its new token.

The client then gets an access token (valid for 1 hour) and a refresh token (30 days, replaced on every exchange), and calls `/mcp` with it.

<details>
<summary>The OAuth 2.1 flow, step by step</summary>

```
MCP client ── POST /mcp ──────────────────────────────▶ 401 + WWW-Authenticate: Bearer resource_metadata="…/.well-known/oauth-protected-resource/mcp"
           ── GET /.well-known/oauth-protected-resource/mcp   (RFC 9728: authorization_servers)
           ── GET /.well-known/oauth-authorization-server     (RFC 8414: endpoints, S256)
           ── POST /api/oauth/register                        (RFC 7591 dynamic registration, public)
           ── open the browser → /oauth/authorize (the frontend consent page; if not signed in, /oauth/login first, which looks different from the normal sign-in page,
                 and before sign-in it shows the app, the return address and the permissions through the public GET /api/oauth/authorize/preview, with a way to cancel)
                 the user approves with their web sign-in: check the app name and return address, the current account (not you? switch account), tick the permissions, limit which tunnels it may use;
                 an earlier connection of the same app can be ticked "replace", and it is revoked once the client has exchanged for the new token
                 the frontend POSTs /api/oauth/authorize → {redirect_to: <redirect_uri>?code=…&state=…&iss=…}
           ── POST /api/oauth/token  (authorization_code + PKCE S256) → access token (1 hour) + refresh token (30 days, rotated on every exchange)
           ── POST /mcp  Authorization: Bearer <access token>
```

- The access token is a JWT with `token_type: "mcp_access"`. A web sign-in token can't call `/mcp`.
- When the answer to a refresh is lost on the way, the client asks again with the refresh token it still has. That works until the new pair has been used once. From then on the old token is refused, and when it turns up more than 30 seconds after it was exchanged, the whole connection ends, because somebody else may hold a copy.
- The REST API accepts an MCP access token only on the routes a token may call (see [cli-tokens.md](cli-tokens.md)). That is how the `telepy` command line's browser sign-in uses it.

</details>

### Scopes

| Scope | On the approval page | Unlocks |
| --- | --- | --- |
| `tunnels:read` | See your tunnels | `list_tunnels`, `tunnel_status`, `lan_hosts` |
| `ssh:exec` | Run commands on your devices | `ssh_session_open`, `ssh_exec`, `shell_open` / `shell_send` / `shell_read` / `shell_resize` / `shell_close`, `lan_wake` |
| `ssh:files` | Read and write files on your devices | `ssh_session_open`, `sftp_list` / `sftp_read` / `sftp_write`, `lan_files` |
| `network:scan` | Discover machines on your devices' networks | `lan_scan`, `lan_check`, `lan_os` (only on tunnels you own or are ADMIN on) |
| `browser:use` | Browse the web as your devices | `browser_ports` / `browser_open` / `browser_navigate` / `browser_read` / `browser_screenshot` / `browser_click` / `browser_type` / `browser_close` |
| `proxy:use` | Use your devices as a network proxy | none over MCP: connections go through `/ws/proxy/`, see [Device proxy](./proxy.md) |
| `tunnels:join` | Join devices | none over MCP: the `telepy` command line and scripts use it, see [Scopes](cli-tokens.md#scopes) |
| `tunnels:share` | Share tunnels | `share_list`, `share_set`, `share_remove`, `share_decline`, `share_group_members` (only on tunnels you own or are ADMIN on; never given unless you tick it, and the page asks you to confirm) |
| `tunnels:delete` | Delete tunnels | `delete_tunnel` (only on tunnels you own or are ADMIN on; never given unless you tick it, and the page asks you to confirm) |

The approval page lists `tunnels:read` and `network:scan` under **Read only**, and everything else under **Can make changes**.

#### Scopes you tick yourself

The approval page never ticks `tunnels:join`, `tunnels:share` or `tunnels:delete` for you. To give an app one of them later, sign in from the app again and tick it this time; in Claude Code, run `claude mcp login telepy`. The new sign-in replaces the old one.

They are on the page only when the app asks for them. A client that follows the MCP specification asks for every scope Telepy lists, and Claude Code is one. When the one you want isn't there:

- **The app's settings list the OAuth scopes to ask for**: it asks for those and nothing else. Write down every scope you want, not just the new one. In Claude Code, that's `oauth.scopes` in the server's configuration.
- **The app names no scope at all**: it gets everything in the table above but these three. Look for a setting about OAuth scopes.
- **A personal API token** has no approval page: it has the scopes you gave it.

### `telepy login` is not an MCP app

The `telepy` command line's browser sign-in goes through the same OAuth, and the approval page says it's the CLI asking. Telepy still keeps it apart from your MCP apps:

- Each sign-in registers as `telepy CLI (<computer name>)`. Telepy keeps that name for clients whose callback is on the computer itself (a loopback address), which is what the real CLI uses; an app that claims the name with a callback anywhere else is refused at registration. The computer name inside the brackets is still whatever the client says.
- These sign-ins are listed on the API page under **CLI sign-ins**. The MCP page, Preferences and the AI activity page leave them out of their MCP app lists.
- Signing in again from the same computer offers to replace the earlier sign-in.
- Each person keeps at most 10 CLI sign-ins. The 11th signs out the one used least recently.
- CLI sign-ins also follow the **MCP apps** feature switch. More in [cli.md](cli.md).

## What an agent can do

![What an MCP app can reach, by scope](images/en/agent-reach.png)

The tools below are grouped by the scope that unlocks them. On the MCP page, the **What can an app reach?** button draws this picture for one of your connected apps: app ─ Telepy ─ device ─ LAN / internet, with the branches its scopes allow lit up.

### See tunnels (`tunnels:read`)

| Tool | What it does |
| --- | --- |
| `list_tunnels` | The tunnels you can see: id, name, online or not, latency, your permission, the target usernames you may use, and the sessions this app has open |
| `tunnel_status(tunnel_id)` | Health, latency, 24-hour uptime, the device's `facts` and `warnings`, and the last 10 gateway events you may read |
| `lan_hosts(tunnel_id)` | The LAN hosts behind a device (found by a scan or added by hand): address, name, open ports, SSH banner, labels, login account, `web` (each web port with its URL, ready for `browser_open` on the same tunnel), `services` and `identity` (what the last scan recognised), `own` (the row of what the device itself listens on, address `localhost`), `gateway`, `missing` (not seen in the last scan of its network) and `since_last` (new, ports opened / closed) `watched` (you watch it), `notes`, `labels` and `also_via` (your other tunnels whose device has the same public IP and lists the same machine: another way in when this device is offline); plus `lan` = the last scan's networks, gateway and what changed since the scan before, and `schedule` = the scheduled rescan (or null) |

- Health is online, degraded (the tunnel is up but the device's sshd doesn't answer) or offline.
- `facts` covers the OS, kernel, uptime in seconds, CPU, memory and root disk in KB, load, ssh version, and whether a reboot is needed. Only people who can log in to the device get it.

### Run commands (`ssh:exec`)

Everything starts with a session. `ssh_session_open` returns a `session_id`, and the other tools take it.

| Tool | What it does |
| --- | --- |
| `ssh_session_open(tunnel_id, username?, idle_timeout_s?, max_lifetime_s?)` | Opens a session and returns `session_id`. Without `username` it uses the tunnel's default (or the only one there is) |
| `ssh_exec(session_id, command, timeout_s?, max_output_bytes?)` | Runs a command without a TTY. Returns `exit_code`, `stdout`, `stderr`, `timed_out`, `truncated` |
| `ssh_session_list` | This app's open sessions and the time left on each |
| `ssh_session_close(session_id)` | Closes a session |
| `shell_open(session_id, cols?, rows?)` | Opens an interactive shell (PTY, `xterm-256color`, 120×40 by default) and returns `shell_id`. At most 2 per session |
| `shell_send(shell_id, input, press_enter?)` | Types `input` as is, control characters included (`\u0003` = Ctrl+C, `\u001b` = Esc). `press_enter` adds an Enter. Up to 64 KiB per call |
| `shell_read(shell_id, timeout_ms?, max_bytes?, screen?)` | Returns the new raw `output`, the current `screen`, `cursor`, `size`, `more`, `exited`. Waits up to `timeout_ms` for new output (default 1.5 seconds, at most 10) |
| `shell_resize(shell_id, cols, rows)` / `shell_close(shell_id)` | Resizes / closes the shell |

How shells behave is in [Interactive shells](#interactive-shells).

### Read and write files (`ssh:files`)

These also work inside a session, opened with `ssh_session_open`.

| Tool | What it does |
| --- | --- |
| `sftp_list(session_id, path?)` | Lists a directory (`~` = the home directory) |
| `sftp_read(session_id, path, offset?, max_bytes?)` | Reads a file: text comes back as UTF-8, anything else as base64. Can be read in pieces |
| `sftp_write(session_id, path, content, encoding?, append?)` | Writes or appends to a file (`encoding`: `utf-8` / `base64`) |
| `lan_files(tunnel_id, host, action, path?, content?, encoding?, append?, offset?, max_bytes?, login?, username?, credential_id?)` | The same for a LAN host behind the device, without a session: `action` = `list` / `read` / `write`. The device's sshd opens the hop and Telepy logs in to the host with its key (the tunnel's service key; unless you own the tunnel or are its ADMIN, only for a login that is one of your allowed accounts) or a saved ssh login of the user's (`credential_id`); the login is kept for 10 minutes and reused. If the host refuses Telepy's key, the tool says so: ask the user to add the key there or save a login |

### Scan the LAN (`network:scan`)

| Tool | What it does |
| --- | --- |
| `lan_scan(tunnel_id, username?, subnets?, ports?, identify?)` | Scans the LAN through the device's sshd and saves what it finds to the host list. With `identify` (the default) each open web port gets one `GET /` (HTTPS ones also show their certificate), so `lan_hosts` can say what each machine is |
| `lan_check(tunnel_id, host, ports?, username?)` | Checks one LAN host again now (by id, address or label): the ports it had open plus the defaults, on that address only, in a few seconds. Same rules as `lan_scan`. Returns the host as it is now (`missing` when it didn't answer) and what changed |
| `lan_os(tunnel_id, host, username?, smb_port?)` | Which operating system one LAN host runs, only on request for that host (never in a scan): the device pings it once (the TTL), Telepy reads its SSH greeting (distributions tag their release) and, when SMB is open, the Windows build and computer name its SMB server sends before any login (no login is tried); `nmap -O` runs too when the device has nmap with root or passwordless sudo. Returns the guess (family, name, confidence) with every clue and its weight, and stores it on the host. Same rules as `lan_scan` |
| `lan_wake(tunnel_id, host, username?)` | Sends a Wake-on-LAN packet to a LAN host from its device (the device runs wakeonlan, etherwake or python3; PowerShell on Windows). Needs `ssh:exec`, an account you may use on the device and a MAC from an earlier scan; the machine usually needs 10–60 s, then `lan_check` it |

- Private ranges only, up to 1024 addresses. A scan takes about a minute.
- Only on tunnels you own or are ADMIN on.
- Read the results with `lan_hosts`: `identity` (product, type such as `router` / `nas` / `hypervisor` / `printer`, OS hint, and which clue gave it away) and `services` (each port's page title, `Server`, certificate or banner).

### Use a browser (`browser:use`)

| Tool | What it does |
| --- | --- |
| `browser_ports(tunnel_id, username?, check?)` | The ports the device listens on right now, web pages first, each with the `localhost` URL to open. A port whose http / https is only guessed from its number is first asked from the device, so the URL is the real one (`check: false` skips that); `check: silent` = nothing answered and the URL is still the guess |
| `browser_open(tunnel_id, username?, url?, idle_timeout_s?, max_lifetime_s?)` | Opens a remote browser (Chromium) through a device and returns `browser_id`. Can open `url` straight away |
| `browser_navigate(browser_id, url)` | Goes to a URL (http / https only, `https://` is added if missing), waits for the page to load, and returns the final URL and title |
| `browser_read(browser_id, selector?)` | Page text: title, URL, visible text (up to 100,000 characters), links. `selector` reads only part of the page |
| `browser_screenshot(browser_id)` | A PNG screenshot (scaled down to 1280 px wide at most), returned as an MCP image content block |
| `browser_click(browser_id, selector? \| text?)` | Clicks by CSS selector or by visible text (link, button, label), with real mouse events |
| `browser_type(browser_id, selector, text, press_enter?, sensitive?)` | Types into a field, optionally pressing Enter to submit. `sensitive` defaults to true, so the audit records only the length |
| `browser_close(browser_id)` | Closes the browser |

The browser's traffic leaves from the device, so it sees the device's LAN, its localhost and its public IP. More in [The agent's browser](#the-agents-browser).

### Share tunnels (`tunnels:share`)

With this scope an app can see and change who uses the tunnels you own or administer. It is made for sentences like "let bob use nas until Friday evening, account pi only".

| Tool | What it does |
| --- | --- |
| `share_list(tunnel?)` | Who can use a tunnel: each person's own share, the groups they come through, what they can do now, what changes by itself later, and the access requests that wait. Without `tunnel`: every tunnel you can share, in short, your own groups, and every group those tunnels are shared with |
| `share_set(tunnel, who, permission, accounts, until, state)` | Shares with a person, or with a group as `group:<name>`, or changes what they have. Everything has to be said every time: an account that is left out is taken away. With `admin`, `accounts` is `["all"]`. `until` is `never`, a length such as `8h` or `7d`, or a time with its time zone |
| `share_remove(tunnel, who, state)` | Ends somebody's own share, or stops sharing with a group |
| `share_decline(tunnel, request, who)` | Declines an access request. No tool approves one; why is told below |
| `share_group_members(group, tunnels, add?, remove?)` | Puts people into a group you made, or takes them out. `tunnels` names every tunnel the group is shared with, because being in the group is what lets people use those (all but the ones where the group's share is paused). For somebody with a share of their own, that share still counts |

- Everything goes by its exact name. When nobody is called that, the app hears up to three names like it: never the whole list, never an email address.
- `state` comes from `share_list`. If somebody changed who can use the tunnel since then, nothing is done, and the app has to look again.
- An app that may use only some of your tunnels sees only those. Of your groups, `share_list` shows it only the ones those tunnels are shared with. In `share_set` it can name any other group too, and a name that is nearly right gets it the names like it there as well. It can't change who is in a group, because a group can reach your other tunnels.
- Whoever loses a tunnel loses what they had there too: their device keys come off once Telepy can reach the device, and their pin and their waiting requests are gone. Sharing it again brings none of that back.

#### Exactly what was said, or nothing

Telepy first works out what everybody could do afterwards, now and at any later moment. If that isn't what was said, or it reaches people who weren't named, nothing changes and the app is told why. Naming a group names the people in it. So an app gets stuck, for example, when:

- somebody else would get or lose something, you included,
- a change to a group would cost somebody in it something that isn't that group's alone: they have it from elsewhere too, or from an approved request (which does end when they lose the tunnel altogether),
- a group would still let that person in, or let them back in once the share ends,
- somebody has something for a while, from an approved request, and would get new settings of their own: a call sets one end for everything, and what was approved has its own,
- a tunnel token they made would stop working,
- somebody would get more on a tunnel that [requires step-up](#tunnels-that-require-step-up).

You can still do all of these yourself. The web and [`telepy share`](cli-commands.md#share-a-tunnel) show you the same consequences first, and then it's your call. There are two exceptions. On a tunnel that requires step-up, giving somebody more (approving a request too) works on the web only, because only the web can ask you to confirm it's you. And your own access is out of your hands: the owner or another ADMIN changes that.

#### Requests are yours to approve

An [access request](cli-commands.md#answer-an-access-request) is written by the very person who wants in, reason included. An app that read it and decided would be taking its orders from them. So it sees who asks, for what and for how long, and that there is a reason, but not the reason. Read it and answer in Telepy, or in a terminal with `telepy share requests` and `telepy share approve`.

This is a reminder, not a wall. An app that may share can still let that person in with `share_set`, only more crudely than an approval: a share has one end for all of it, so there is no adding `root` for an hour to a share that lasts, and the request goes on waiting. And an app that runs commands on your own computer can run your `telepy`. What really holds it back is what you decide: whether it gets this scope, which tunnels it may use, and [step-up](#tunnels-that-require-step-up) on the tunnels that matter. And you are [told each time](#notifications-and-audit) it changes who can use a tunnel.

> [!NOTE]
> With a [personal API token](#no-browser-use-an-api-token) that has `tunnels:share`, an app can do everything the CLI can, approving included: the same token works on the [REST routes](cli-tokens.md#sharing-with-a-token).

## Sessions and limits

A session is one SSH connection to the device, shared by all its commands, so there's no new handshake per command. Each command opens its own channel, and one session can have at most 4 at a time.

Agents don't always remember to hang up, so every session closes by itself.

### Limits

| Limit | Default | Notes |
| --- | --- | --- |
| Idle timeout (`ai_session_idle_timeout`) | 600 seconds | A running command doesn't count as idle |
| Maximum lifetime (`ai_session_max_lifetime`) | 7200 seconds | Always closed when it's reached |
| Sessions per user (`ai_max_sessions_per_user`) | 3 | All apps together, SSH sessions and agent browsers counted together. 0 = agents may not open sessions |
| Command timeout | 60 seconds | At most 600. On timeout Telepy sends `KILL` and closes the channel |
| Output per stream | 64 KiB | At most 1 MiB. Past the limit it keeps the first quarter and the last three quarters |

- An agent may ask for a shorter `idle_timeout_s` / `max_lifetime_s`, but never more than the site settings, and never under 10 seconds.
- Admins set the first three on **Site settings → AI access (MCP)** (the same page shows the MCP endpoint URL). Changes apply to newly opened sessions.
- A session belongs to a credential, not to an MCP connection: MCP version 2026-07-28 has no transport sessions. So each session is tied to one OAuth grant or one personal API token, and different apps and tokens can't see each other's sessions.

### When a session closes

| Closes when | Reason (`reason` in notifications and the audit) |
| --- | --- |
| the agent calls `ssh_session_close` | `closed_by_agent` |
| the user, the tunnel owner or an admin closes it on the web (AI activity or Live sessions, `DELETE /api/ai/sessions/{id}`), or an admin turns off the **MCP apps** feature for that person | `closed_by_user` |
| it has been idle longer than `ai_session_idle_timeout` | `idle` |
| it has been open longer than `ai_session_max_lifetime` | `max_lifetime` |
| the device goes offline, or the connection drops | `device_offline` / `disconnected` |
| the grant or personal API token is revoked or expires, or the account is disabled | `revoked` |
| the tunnel is deleted | `tunnel_deleted` |
| the permission or username is taken away (unshared, share expired, allow-list shrunk…) | `permission_removed` |

Telepy checks every 30 seconds. Revoking a grant or token closes its sessions at once, and changes such as unsharing or a new permission trigger an immediate re-check.

## Interactive shells

A shell lets an agent work the way you would in a terminal: answer prompts, drive a TUI, watch a screen change.

- A shell is one PTY channel on the session's existing connection. It shares the session's 4 channels with `ssh_exec`, and a session can have at most 2 shells.
- Telepy keeps reading the output in the background (for the screen model and the recording), so an agent that stops reading doesn't stall the device.
- `screen` in `shell_read` comes from a vt100 model of the terminal: plain text, one line per row.
- Output nobody has read is kept up to 256 KiB. Past that the oldest goes, and `dropped_bytes` says how much.
- A shell closes on `shell_close`, when its session closes for any reason, or when the session's `idle_timeout` passes with no send or read (checked every 30 seconds).
- Using a shell counts as using the session, so the session won't idle out underneath it.
- **Recording**: if the tunnel has **Record web terminal sessions** on, agent shells are recorded too, as asciicast (`kind: agent`, labelled "MCP agent" on the Recordings page).
- On **Live sessions**, an agent session's row shows how many shells are open (`shells` in `/api/sessions` and in `/api/ai/sessions`).

Every Enter at a shell prompt also goes through the command rules, see [Shells are checked too](#shells-are-checked-too).

## The agent's browser

The agent's browser is an ordinary remote-browser session: Chromium in the browser container, going online through the device, counted against `remote_browser_max_sessions`. The only difference is who drives it.

- The agent drives it through the session manager inside the browser container. The backend never connects to Chromium's DevTools itself. More in [remote-browser.md](remote-browser.md).
- It shares the per-person limit `ai_max_sessions_per_user` with SSH sessions, and the same idle and lifetime limits.
- It closes when the device goes offline, the grant is revoked, the permission or username is taken away, or the remote-browser session disappears.
- Tunnels that require step-up refuse it.
- It shows up in the tunnel's "who is using it" list and on **Live sessions** (kind `browser`, client = the app's name), and can be ended there. Later tool calls then answer "ended by <who>".
- Opening and closing write `browser_open` / `browser_close` events to the tunnel's Logs.
- Notifications reuse `AI-SESSION-OPENED` / `AI-SESSION-CLOSED` with an extra `kind: "browser"`. The data of the `mcp.session_*` webhooks carries `kind` too.
- The audit records URLs and selectors. Text typed with `browser_type` is recorded only as a length, unless the agent passes `sensitive: false`. Screenshots are never stored.

## Guard rails

### Same rules as the web

An agent gets exactly what you would get in the web app:

- You need VIEW permission on the tunnel.
- The target username must be on your allow-list. On a shared tunnel, that means only the usernames allowed when it was shared, the same as the web terminal.
- **Feature permissions** (Admin → Users & access → Feature permissions) apply too. If an admin turns a feature off for someone, the matching tools return an error (`isError`) that says so.

| Tools | Need the feature |
| --- | --- |
| `ssh:exec` tools | Web terminal |
| `ssh:files` tools | File manager |
| `lan_hosts`, `lan_scan`, `lan_check`, `lan_os` (and `lan_files`, which also needs the file manager) | LAN discovery |
| `browser:use` tools | Remote browser |
| `share_set` and `share_group_members`, to give anybody more (without it they still make a share smaller and take people out, and `share_list`, `share_remove` and `share_decline` work as before) | Share tunnels |

If the app simply wasn't given a scope, the error tells the agent to ask you to sign in from the app again and tick it ([three are never ticked for you](#scopes-you-tick-yourself)). An app on a personal API token hears that it takes another token, since a token's scopes can't be changed.

### Tunnels that require step-up

Some tunnels ask everyone to confirm with a second factor before every session. An agent can't do that, so on those tunnels it can't open SSH sessions or browsers, run `lan_scan`, or delete the tunnel. Nor can it give anybody more access there; taking access away works.

`list_tunnels` shows `requires_step_up` and `share_list` shows `asks_first`, so the agent knows before it tries.

### Command rules (`ssh_exec`)

![How a command is decided: split, site-wide rules, personal rules, verdict](images/en/command-decision.png)

The rules on the **Command rules** page cover agents' commands too. A rule can also apply to agents only (`via: agents`). `telepy exec`, `telepy run` and scripts that run commands over the REST API count as agents.

#### Two kinds of rule

- **Personal rules**: everyone writes their own. With **Everyone** or **Shared users only**, a rule applies only on tunnels where its author is *currently* the owner or an ADMIN.
  - **Only me** covers just the author's own commands, on any tunnel they use. Handy as a guard on your own agent while it works on someone else's tunnel. Nobody else can see an "Only me" rule.
- **Site-wide rules**: written by admins (Admin → Rules & alerts → Command rules). By default, a tunnel's owner or ADMIN may turn one off on the tunnels they manage. With **Let people override** off, the rule is enforced and nobody can turn it off.

#### What each action does

When a command matches several rules, Block beats Needs approval, which beats Remind.

- **Block**: the command doesn't run. The tool returns an error (`isError`) naming the rule and its note.
- **Needs approval**: Telepy files an approval request, and the tool call waits up to 45 seconds. Approved: the command runs and the result comes back. Denied, or the request expired with nobody approving it: an error.
- **Remind**: the command runs as usual, and the `ssh_exec` result carries an extra `reminder` (the rule's note, or its pattern if there's no note). The agent should pass it on to you. The REST `POST /api/ai/sessions/{id}/exec` does the same.
- **Allow (exception)**: matching commands skip the Block, Needs approval and Remind rules of the same author. All site-wide rules count as one author, whichever administrator wrote them.

More about approvals:

- The approvers are the people the rule names. If it names nobody, it's the tunnel's owner and ADMINs, and for an "Only me" rule it's the author.
- Approvers see the request at the bottom right of the web app, and can also handle it on the Command rules page.
- If nobody has decided within the 45 seconds, the error says it's still waiting. The agent should tell you, then call **the exact same command** again once it's approved.
- An approval can be used once within 10 minutes (same app, tunnel, account and command).
- When an agent runs as someone who may approve, its command still waits for a click. Nobody grades their own homework, agents included.

More about reminders and exceptions:

- A reminder doesn't wait for anyone and doesn't appear under **History** on the Command rules page. Each person can mute a reminder for themselves, unless an admin has enforced it.
- A site-wide exception exempts site-wide rules; a personal one exempts only the same person's rules.
- A tunnel owner's or ADMIN's exception also exempts overridable site-wide rules on the tunnels they manage, but not enforced ones.
- Someone else's exception never overrides your rules.

Blocked, waiting and denied commands are all recorded in the AI audit as failed `ssh_exec` calls. The requests and their outcomes also appear under **History** on the Command rules page.

#### Shells are checked too

For every Enter an agent presses at a shell prompt with `shell_send`, Telepy checks the line the same way as in the web terminal: what the screen shows, together with what was typed. What was typed is checked even while a slow connection keeps the screen behind. What the shell fills in by itself (a Tab completion, an earlier command from its history) shows only on the screen. Telepy waits for it for up to 0.6 seconds, and can miss it when it takes longer.

- **Block**: Telepy sends Ctrl+C instead, and the tool returns an error.
- **Needs approval**: like `ssh_exec`, it waits up to 45 seconds and sends the Enter once approved. While it's still waiting, the line stays at the prompt. After approval the agent sends `input: ""` with `press_enter: true` to run it (again, once within 10 minutes).
- Input typed after an Enter that wasn't sent is discarded, and the tool says how many bytes.
- **Remind**: the line is sent as usual, and the `shell_send` result carries `reminders` (one sentence for each Enter it applied to). When a later line of the same input is held back, they are in the text of that answer.
- An Enter inside a full-screen program (vim, less) is not checked.

## Notifications and audit

When a session opens or closes, `/ws/notifications` sends `AI-SESSION-OPENED` / `AI-SESSION-CLOSED` to the session's user and the tunnel owner. It carries `details`, `tunnel_id`, `session_id`, `by`, `client`, plus `reason` on close.

So if someone you shared a tunnel with points an agent at it, you'll know.

When an app changes who can use a tunnel, you get **Sharing changed outside the web**: which app, the number of its sign-in (the one in the list on the **MCP** page) and who got what. The tunnel's Logs say the same. For an app on a personal API token the notice names that token instead, and you revoke it on the **API** page.

Every tool call writes one audit row (one that was turned away before it began, for a missing argument or permission, may leave none):

- who, which app, which tunnel and username,
- the command or path (up to 2000 characters), or who was to get what,
- exit code, duration, output bytes, error, and source IP.

Up to 100,000 rows are kept, each for 90 days, and they're hash-chained against tampering.

> [!WARNING]
> The command text is recorded in full. The audit log has a perfect memory and no tact, so don't let an agent put passwords on a command line.

Where to read it:

- **AI activity**: your own calls, open sessions and MCP apps.
- **All AI activity**: everyone's, in the admin area.
- The API: `GET /api/ai/activity` and `GET /api/ai/sessions` default to `?scope=mine`, admins included. That means yours, plus those on tunnels you own.
- `scope=all` returns everything and is for admins only (anyone else gets 403 `admin_only`). `activity` can also be filtered by `tunnel_id`, `user_id` and `grant_id`.

## Revoking access

- Revoke an app on the **MCP** page, under **Preferences → MCP apps**, or in **Your MCP apps** on the AI activity page. Admins can revoke anyone's from the **Manage User** dialog.
- Every `/mcp` request re-checks the grant and the user, so a revoke takes effect at once. The app's open SSH sessions, shells and browsers close immediately.
- Revoking a personal API token closes its open sessions at once, too.
- **What an app shared stays shared.** Revoking it closes its own way in, not that of the people it let in. Those shares you end yourself.
- **Disabled account**: its grants and personal API tokens are suspended, not revoked. `/mcp` refuses them at once and open sessions close. Re-enable the account and they work again.
- **MCP apps feature turned off** for someone: all their apps get a 401, as if revoked, and their open agent sessions end. Turn the feature back on and the apps work again.

## Without MCP: REST and the CLI

The same actions exist as a REST API. That's what `telepy exec` and `telepy browse` use (see [cli-reference.md](cli-reference.md)).

- Commands: `/api/ai/sessions*`.
- Remote browser: `/api/browser/sessions*`, listed below.

| Request | Does |
| --- | --- |
| `POST /api/browser/sessions {tunnel_id, username?, url?}` | Opens a browser → `{id, …}` |
| `POST …/{id}/navigate {url}` | Goes to a URL |
| `GET …/{id}/text?selector=` | Page text |
| `GET …/{id}/screenshot` | Screenshot (image/png) |
| `POST …/{id}/click {selector \| text}` | Clicks |
| `POST …/{id}/type {selector, text, press_enter?, sensitive?}` | Types |
| `DELETE …/{id}` | Closes it |
| `GET /api/browser/sessions` | Lists open browsers |

- Limits, presence, Live sessions, automatic closing and the audit all work the same as over MCP.
- A personal API token or an OAuth app's token needs `browser:use`. A web sign-in can call these too (client name "Telepy web sign-in").
- A browser belongs only to the credential that opened it.
- A tunnel that requires step-up answers 403 `step_up_refused`.

## Security notes

A short list of what to keep in mind before you approve an app:

- An app never gets more than you have, and only the scopes and tunnels you approved.
- `ssh:exec`, `ssh:files` and `browser:use` can change things. A browser opened through a device reaches that device's LAN and localhost.
- The full command text goes into the audit log. Keep passwords off command lines.
- Command rules check `ssh_exec` and every Enter at a shell prompt, but not Enter inside a full-screen program such as vim or less.
- On a tunnel that requires step-up, an agent can't log in, delete the tunnel or give anybody more access.
- `tunnels:share` decides who else gets in, and an app can be talked into things. Give it only the tunnels it needs, and keep step-up on the ones that matter.
- When someone's agent connects to a tunnel you own, you're notified.
- The `telepy CLI (…)` name can only be registered by a client that returns to the local computer, so a website can't pose as the CLI on the approval page. The computer name in it is self-reported: a label, not proof. Other apps' names are entirely their own claim, which is why the approval page shows where each one returns to.

## Check it by hand

```bash
# 401, and discovery points at the metadata
curl -si -X POST https://telepy.example.com/mcp -H 'content-type: application/json' -d '{}' | grep -i www-authenticate
curl -s https://telepy.example.com/.well-known/oauth-protected-resource/mcp
curl -s https://telepy.example.com/.well-known/oauth-authorization-server
```

<details>
<summary>Automated tests (for contributors)</summary>

- `tests/oauth_api.rs`: the OAuth flow.
- `tests/mcp_api.rs`: end to end against a fake device sshd. Covers exec, SFTP, timeouts, truncation, scopes, limits, revocation, automatic closing, share notifications, interactive shells (screen, control characters, recording, command rules), and the agent browser against a fake session manager.
- `tests/mcp_share.rs`: the sharing tools over HTTP: who sees what, names, every reason to stop, the log and the notices. `tests/access_as_said.rs`: when "exactly what was said, or nothing" is judged.
- `tests/api_tokens.rs` and `tests/api_token_calls.rs`: personal API tokens calling `/mcp` and REST, and the call log.
- `tests/features.rs`: feature permissions blocking tools.
- `docker/kasm-browser/tests/test_cdp.py`: the browser actions on the session manager's side.

</details>
