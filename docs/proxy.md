# Device proxy

<p align="center"><b>English</b> | <a href="./proxy.zh-TW.md">繁體中文</a> | <a href="./proxy.ja.md">日本語</a></p>

The device proxy turns a tunnel into a network proxy. A program connects to Telepy with a token, and the device's own SSH server opens the connection to the destination. The destination sees the device's address, and `localhost` means the device.

Nothing is installed or run on the device. It is the same forward its sshd already makes for `ssh -D` and for the [remote browser](./remote-browser.md); the proxy only gives it a door that apps can use.

## What it's good for

- **Your own browser, leaving from the device.** `telepy proxy box --browser` opens Chrome through the device. It does the job of the remote browser without a browser running on the server, and it is as fast as your own machine.
- **Tools that take a proxy.** `curl`, package managers, database clients, anything that reads `HTTPS_PROXY` or speaks SOCKS5.
- **Apps you connect.** An app signs in with OAuth, the person picks which tunnels it may use, and the app then opens connections through them.

The remote browser is still the one to use when nothing can be installed on the computer in front of you, and for scripted browsing (`telepy browse`, MCP agents), which needs a browser Telepy can drive.

## Who can use it

The device proxy is on by default. An administrator can turn it off for everyone in **Site settings → Features → Device proxy → Allow the device proxy**.

A person can use it when all of these hold:

| Check | Where it is set |
| --- | --- |
| The **Device proxy** feature is on for them | Users & access → Feature access |
| Their token or app holds `proxy:use` | the API page, or the approval page of the app |
| The tunnel is one the token or app was given | chosen when the token is created or the app approved |
| They may see the tunnel and use a device account on it | the tunnel's sharing and accounts |
| The tunnel does not ask for verification before every session | the tunnel's settings (step-up tunnels are refused) |

## From your own computer

```sh
telepy login https://telepy.example.com
telepy proxy                       # the tunnels you may proxy through
telepy proxy box                   # a proxy on 127.0.0.1:8118, HTTP and SOCKS5 on the same port
telepy proxy box --browser         # the same, plus Chrome using it (a separate profile)
curl -x http://127.0.0.1:8118 https://ifconfig.me     # the device's address
```

A normal `telepy login` already includes the proxy permission. If your sign-in is older than that, `telepy proxy` signs you in again by itself the first time. `telepy proxy` needs no SSH key and no admin rights. It only uses the web port, so it works wherever the Telepy web page opens. Each connection your programs make becomes one WebSocket to Telepy.

`--browser` looks for Chrome, Chromium, Edge or Brave and starts it with the proxy and its own profile folder, so your everyday browser and its settings are untouched. With any other browser, set its proxy to `http://127.0.0.1:8118` yourself.

Compared with the other ways to reach a device's network:

| | Needs | Carries | Good for |
| --- | --- | --- | --- |
| `telepy proxy` | a token with `proxy:use` | TCP, through a proxy setting | a browser, curl, tools with a proxy option |
| `telepy forward` / `ssh -L` | your SSH key on the device | one port | one service at a fixed local port |
| `telepy vpn` | your SSH key and admin rights here | every address, no proxy setting | programs that can't use a proxy |
| Remote browser | nothing on your computer | a browser's picture | a computer you can't install on |

## From an app

### Getting a token

- **OAuth** (an app other people connect): the same authorization server MCP clients use, described in [MCP](./mcp.md). Ask for the scope `proxy:use`. On the approval page the person chooses **All tunnels** or **Only selected**, and the app can list and use only those.
- **A personal API token** (your own scripts): the API page → **Your tokens** → create one with `proxy:use`, optionally limited to some tunnels.

### Listing tunnels

```sh
curl -H "Authorization: Bearer $TELEPY_TOKEN" https://telepy.example.com/api/proxy/tunnels
```

The answer lists the tunnels this token may proxy through, the device accounts on each, whether each is usable right now (`blocked` is `null`, or `step_up` / `no_account` / `offline`), and the endpoints.

### Opening a connection

One WebSocket is one TCP connection:

```
wss://telepy.example.com/ws/proxy/?tunnel=<id or name>&host=<host>&port=<port>[&account=<device account>]
Authorization: Bearer <token>
```

Telepy checks everything and has the device connect **before** it upgrades. So a failure is an ordinary HTTP answer with `{error, code}`, and a `101` means the device reached the destination. From then on binary frames are the connection's bytes, and either side closing ends it.

**Keeping it alive, and closing one direction only.** Telepy sends a WebSocket ping every 20 seconds and ends a connection from which nothing at all arrived for 40 seconds, so a client that vanished (a laptop asleep, a changed network) does not hold its place among the connections; any WebSocket library answers pings by itself. A WebSocket can't close one direction only: after a Close neither side may send. For a program that finishes sending and then waits for the answer, add `&halfclose=1` to the URL. When the `101` carries the header `X-Telepy-Half-Close: 1`, Telepy agreed, and from then on **an empty binary frame means "this side has finished"**, in either direction, while the other direction goes on; send the real Close once both have finished. Without the header (an older Telepy) nothing changes. `telepy proxy` and `telepy vpn --over proxy` do this by themselves.

| Status | `code` | Meaning |
| --- | --- | --- |
| 401 | `token_required`, `token_invalid` | no token, or it is invalid, expired or revoked |
| 403 | `proxy_disabled`, `token_scope`, `feature_disabled`, `step_up_refused`, `no_account` | one of the checks above said no |
| 404 | `tunnel_not_found` | no such tunnel for this token |
| 400 | `bad_request`, `bad_target`, `username` | a missing parameter, a host that isn't a plain name or address, or an account you may not use |
| 429 | `proxy_busy` | too many connections through this tunnel, or too many tunnels for this token, at once |
| 502 | `device_offline`, `device_login_failed`, `resolve_failed`, `connect_failed` | the device is away, or it could not reach the destination |

The API page's **Proxy** tab shows these endpoints for your server with examples filled in.

## A standard proxy address

Some programs only take a proxy URL. For them an administrator can open a second way in: an ordinary HTTPS proxy.

```sh
curl -x "https://box:$TELEPY_TOKEN@proxy.example.com:8444" https://ifconfig.me
```

The **user name is the tunnel** (its name or id; add `@account` to pick a device account) and the **password is the token**. Programs that set headers themselves can send `Proxy-Authorization: Bearer <token>` with a `Telepy-Tunnel: <tunnel>` header instead. Without credentials the answer is `407`, so a browser asks for them. Everything after that is the same as the WebSocket way: the same checks, the same sessions, the same log lines.

To open it, set these in `.env` and restart:

| Variable | What it does |
| --- | --- |
| `PROXY_PORT` | The host port the proxy endpoint is published on, e.g. `8444`. Empty = no endpoint |
| `PROXY_URL` | The address people put in their proxy setting, e.g. `https://proxy.example.com:8444`. Can also be set in **Site settings → Server → Addresses** |
| `PROXY_TLS_CERT`, `PROXY_TLS_KEY` | A certificate chain and its key (PEM, paths inside the container, e.g. under `/data`). With both, the endpoint is an HTTPS proxy. Without them it is plain HTTP, and something in front must do TLS, because the token travels in the request |

The proxy address needs a name that reaches the server **directly**. A CDN, and most web proxies, pass web requests but not `CONNECT`, which is the same reason SSH often gets its own name. **Site settings → Server → Addresses** shows the web address, the SSH host and the proxy address side by side.

If no proxy address is set, nothing is lost: the device proxy rides WebSockets on the web address, and `telepy proxy` gives programs an ordinary proxy on the person's own computer.

## What Telepy checks and records

All connections of one token (or app) through one tunnel as one device account form a **proxy session**.

- Opening and closing a session each write one line to the tunnel's log. The closing line says how many connections there were, how much was sent and received, and where they went (the first 20 destinations). For a token with a destination list it also says how many connections the list refused, and to where.
- Open sessions are listed on the API page's Proxy tab, where the person, the tunnel's owner or an administrator can end one. Ending it cuts every connection at once.
- Telepy looks again every 10 seconds. A revoked token, a disabled account, a removed share, an account taken off the tunnel, the feature or the site switch turned off: any of these cuts the session.
- Telepy never looks inside the connections. An HTTPS connection stays encrypted between your program and the site.

## Keeping a device to one destination

A token with `proxy:use` reaches whatever the device can reach: its network, its own localhost and the internet. When a device is only there so programs can get to one service, say a database, tell its sshd so. A leaked token then opens that database and nothing else, which is bad enough. There are two places to say it, and they stack.

**On the token.** When you create a token (personal or tunnel token) and tick `proxy:use`, **Where the proxy may connect** offers **Only these destinations**: one `host:port` per line, or `host:*` for any port. Telepy checks each connection against the list before anything reaches the device and refuses the rest with `destination_not_allowed`, so the list holds even when the device's sshd forwards anywhere. It matches the name the program asks for: `postgres:5432` and `10.0.0.5:5432` are different entries, even when one is the other. A list can't be edited afterwards; make a new token. The token lists show the result under each token's name: **Proxy only to …** for a list, and a warning-toned **Proxy reaches anywhere** for a token that has `proxy:use` and no list. The ⓘ on the row opens the token's details, with every destination. It covers the proxy only: a token that also has `browser:use` or `network:scan` reaches past it through those, and the dialog says so when they are ticked.

**On the device.** In the device's `sshd_config`, for the account Telepy logs in as (here `deploy`):

```
Match User deploy
    AllowTcpForwarding local
    PermitOpen postgres:5432
```

`PermitOpen` takes several `host:port` entries separated by spaces, and `*` as the port. Check the file with `sshd -t`, then restart sshd. Telepy logs in to the device as the account picked for the tunnel or the tunnel token, so a `Match User` block for that account leaves everyone else's forwarding as it was.

**Write the name the program sends.** On a Linux device the name reaches sshd as it was asked for, so `PermitOpen postgres:5432` matches a program asking for `postgres:5432`. On a Mac device Telepy looks the name up first (see Limits), so sshd sees an address: list the IP there, as in `PermitOpen 10.0.0.5:5432`.

A destination the device refuses comes back as `device_refused_destination` with its `host:port`, not as a failed connection.

## Limits

- TCP only. No UDP and no ping.
- Two limits, both in Site settings → Device proxy. **Tunnels at once per token** (default 8): each tunnel (and device account) a token proxies through is one session, and a token may hold this many. **Connections per token and tunnel** (default 128): how many connections one session may have open at once. So one token reaches at most 8 × 128 connections by default.
- A session with no connections closes after 60 seconds; the next connection opens a new one.
- Names are looked up by the device. On a Mac device Telepy resolves the name on the device first, because Apple's sshd ends the whole connection when it is handed a name.

## Troubleshooting

| What you see | What to do |
| --- | --- |
| `proxy_disabled` | An administrator turned it off; it is switched back on in Site settings → Device proxy |
| `token_scope` | Run `telepy login` again (an older sign-in lacks the permission), or make a token with `proxy:use` ticked |
| `step_up_refused` | That tunnel asks for verification before every session. Use the web or ssh for it |
| `destination_not_allowed` | The token has a destination list and this one is not on it. Ask for the name exactly as listed, or make a new token |
| `device_refused_destination` | The device's sshd doesn't forward there (`PermitOpen`, or `AllowTcpForwarding` off for that account). Use a destination it lists, or add it in its `sshd_config` |
| `connect_failed` | Nothing answers at that `host:port` as seen from the device, or a firewall drops it. Try it on the device: `nc -vz host port` |
| A page loads its text but not its pictures | The page needs more connections than the limit allows. Raise it in Site settings → Device proxy |
| `telepy proxy` says the port is taken | Pick another with `--port`, or `--port 0` for any free one |
