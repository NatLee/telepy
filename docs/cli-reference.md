# `telepy` command reference and troubleshooting

<p align="center"><b>English</b> | <a href="./cli-reference.zh-TW.md">繁體中文</a> | <a href="./cli-reference.ja.md">日本語</a></p>

The `telepy` commands with the scope each needs, the exit codes, the environment variables, what to do when something fails, and how releases are built. Installing and signing in are in the [CLI guide](cli.md), and worked examples are in [Everyday commands](cli-commands.md) and [A device's network](cli-vpn.md).

## Command reference

Every command also takes `--server <url>` and `--token tpt_…` (or `TELEPY_URL` and `TELEPY_TOKEN`) to choose the server and the credential for that run, and `--color auto|always|never`.

In a terminal, a command that lacks only *which one* shows a list to pick from instead of failing: the tunnel of `ssh`, `sftp`, `status`, `vpn`, `proxy`, `forward`, `run`, `keys check` and the `lan` commands (all but `lan add`), the host of `lan check` / `wake` / `os` / `watch` / `show` / `edit` / `rm`, the port `forward` reaches, the snippet of `run`, the session of `sessions end`, the recording of `recordings play`, the browser of `browse close` / `text` / `shot`, the sign-up of `admin users approve` / `decline`, the tunnels of `config install` / `config remove`, the tunnel and the person of `share add` / `edit` / `rm`, the request of `share approve` / `decline`, and the group of `share group edit` / `rm`. After the pick, `vpn`, `forward`, `proxy`, `lan scan` and `recordings play` show their settings and defaults before they start (Enter starts, ← → change one). In a pipe, with `--plain` or `--json`, or in CI nothing is asked. `telepy` with nothing after it lists the commands to pick from in the same way (Esc prints the plain list as before, Ctrl+C just leaves); `telepy --help` is always plain text.

<details>
<summary>Every command, what it does and the scope it needs</summary>

Whatever the last column says, finding a tunnel in your list, whether you name it or pick it from the menu, also needs `tunnels:read`.

| Command | What it does | Scope |
| --- | --- | --- |
| `telepy login [url]` | Sign in through the browser (without `url`, a terminal asks for the server's address), or with a code over SSH ([Sign in with a code](cli.md#sign-in-with-a-code): `--device` / `--no-device`); `--token` / `--with-token` signs in with a token, `--scope` and `--no-browser` as in [Sign in](cli.md#sign-in) | — |
| `telepy logout` | Forget the sign-in; a browser sign-in is also revoked on the server | — |
| `telepy whoami` | Who you are, with which token or app, scopes, tunnels and expiry | — |
| `telepy password` | Change your Telepy password; every browser signed in to your account is signed out unless `--keep-sign-ins` | — |
| `telepy mfa` | Two-step sign-in: what is set up (`--json`); `totp add` (`--no-qr`, `--save-codes`), `totp remove`, `recovery-codes` (`--save-codes`), `passkey add` (in your browser) | — |
| `telepy admin users` | Administrators: the accounts (`--pending`: sign-ups waiting, `--json`); `create <name>` (`--email`, `--admin`, `--role`, `--group`, `--google`, `--temporary-password`, `--expires`), `reset-password <name>` (`--temporary`, `--keep-sign-ins`), `approve <name>`, `decline <name>` (`--reason`). `telepy login` only, a code for every change | — |
| `telepy ls` | Tunnels with health, latency, accounts, labels and group (a `?` = it couldn't be read this time; `null` with `--json`); `--label`, `--group`, `--online`, `--json` | `tunnels:read` |
| `telepy status [<tunnel>]` | One tunnel: health, public and LAN addresses, uptime, device facts and warnings; accounts that couldn't be read are `?` / `null` here too | `tunnels:read` |
| `telepy ssh [<target>]` | SSH into the device, or with `<tunnel>/<host>` into a machine behind it; `-N`, `-L`, `-R`, `-D`, `-i`, `--ssh-opt`, `--via`, `--new` (sign in again, not the kept connection), a command after `--` | `tunnels:read` + your SSH key |
| `telepy scp [-r] <from>… <to>` | Copy files and folders, with one progress on a terminal; the remote side is `<tunnel>[@account]:<path>` | `tunnels:read` + your SSH key |
| `telepy sftp [<target>]` | Browse the device's files at a prompt: `ls`, `cd`, `get`, `put`, `rm` and sftp's other commands, with one progress per copy on a terminal | `tunnels:read` + your SSH key |
| `telepy rsync [rsync options…] <from>… <to>` | Sync with rsync over the same ssh, with one progress on a terminal; `--identity`, `--ssh-opt`, `--via` go before rsync's options | `tunnels:read` + your SSH key |
| `telepy forward <target> <host>[:port]` | Bring a port behind the device to this computer (`ssh -L`); `--open`, `--local`, `--https` | `tunnels:read` + your SSH key |
| `telepy vpn-service [status\|install\|remove]` | The optional service that lets `telepy vpn` start without asking for admin rights; `status` (the default) says what is installed and in use | none |
| `telepy config vpn-admin [ask\|touchid\|password\|service]` | Show or choose how `telepy vpn` gets admin rights on this computer (`ask` = ask again at the next run; `touchid` on macOS only) | none |
| `telepy vpn [<target>] [<network>…]` | Send everything through the device until Ctrl+C, or only the networks you name (`--lan-only` = the device's own) (TCP and DNS, names under `--dns-domain`, optionally from `--dns-server`; ping and UDP through the device's carrier when it has one); with `--no-carrier` nothing runs on the device; reconnects by itself; needs admin rights, asked the way you chose | `tunnels:read` + your SSH key |
| `telepy config install` | Put your devices into a file of their own in `~/.ssh/telepy.d/`, included at the top of `~/.ssh/config`; tunnels (`box@root` for one account) or `--all` (with neither, a terminal lists them to tick), `--print`, `--file`, `--via ssh` or `--via web` to keep to one port, `--take-over` | `tunnels:read` |
| `telepy config update` | Bring that file up to date with Telepy; `--check`, `--json`, `--take-over` | `tunnels:read` |
| `telepy config remove` (or `rm`) | Take tunnels out of that file; without tunnels, a terminal lists them to tick; `--all` deletes it | — |
| `telepy config tidy` | Simplify an ssh config; `--check`, `--wildcards`, `--yes`, `--file`; no sign-in needed | — |
| `telepy exec <targets> -- <command>` | Run a command on one or more devices; `--label`, `--group`, `-u`, `--timeout` (default 60, at most 600), `--wait-approval`, `--json` | `ssh:exec` |
| `telepy cp <from> <to>` | Copy a file to or from a device (or a machine behind it: `<tunnel>/[login@]<host>:<path>`) over SFTP | `ssh:files` |
| `telepy sessions` (or `sessions ls`) | Live sessions on your tunnels; for a laptop's ssh, `VIA` says which of Telepy's ports it came in on | `tunnels:read` |
| `telepy sessions end <id>` | End one live session | `tunnels:manage` |
| `telepy recordings ls` | List recordings, newest first; `--tunnel` | `ssh:exec` |
| `telepy recordings play <id>` | Play one in this terminal; `--speed` (default 1), `--idle-limit` (default 2 s) | `ssh:exec` |
| `telepy snippets ls` | Your snippets, the site's, and a tunnel's with `--tunnel` | `ssh:exec` |
| `telepy run <snippet> <target>` | Run a toolbox snippet; `--var name=value`, `-y`, `--timeout` | `ssh:exec` |
| `telepy lan ls <tunnel>` | The LAN hosts Telepy knows behind a device | `tunnels:read` |
| `telepy lan map <tunnel>` | The scanned networks as a 16 × 16 map per /24: hosts, the gateway, the device itself, machines not seen this time, free addresses (the web app's IP map) | `tunnels:read` |
| `telepy lan add <tunnel> <address>` | Add a host by hand; `--label`, `--user`, `--port` | `tunnels:manage` |
| `telepy lan scan <tunnel>` | Scan the device's network and list what was found, with what each machine is and what changed since the scan before; `--subnet`, `--ports`, `--no-identify`, `--account`, `--json` | `network:scan` |
| `telepy lan show <tunnel> <host>` | What one host is and what each port showed | `tunnels:read` |
| `telepy lan check <tunnel> <host>` | Probe one host again now: the ports it had open plus the defaults, that address only; `--ports`, `--json` | `network:scan` |
| `telepy lan schedule <tunnel>` | Show or set the scheduled rescan; `--every 1h\|6h\|12h\|1d\|1w\|off`, `--subnet`, `--ports`, `--no-identify`, `--account` | `tunnels:read` to show, `network:scan` to set |
| `telepy lan watch <tunnel> <host>` | Be told when scans find it gone, back or with other ports; `--off` | `tunnels:manage` |
| `telepy lan wake <tunnel> <host>` | Send a Wake-on-LAN packet from the device (wakeonlan, etherwake or python3 on it); `--account` | `ssh:exec` |
| `telepy lan os <tunnel> <host>` | Which OS one host runs, on request only: a ping from the device, its SSH greeting, its SMB's Windows build (no login), `nmap -O` when the device has nmap and root; prints the guess and every clue; `--smb-port`, `--account`, `--json` | `network:scan` |
| `telepy lan edit <tunnel> <host>` | Change the name, login, SSH port, labels (`--labels a,b`) or note (`--note`); an empty value clears it | `tunnels:manage` |
| `telepy lan rm <tunnel> <host>` (or `remove`) | Remove a host by id, address or label | `tunnels:manage` |
| `telepy browse <target> [url]` | Open a scripted browser and print its id (same as `browse open`) | `browser:use` |
| `telepy browse ls` / `go` / `text` / `shot` / `click` / `type` / `close` | List the browsers this sign-in has open, or act on one by its id | `browser:use` |
| `telepy api tokens` | Your tokens with their call summary | — |
| `telepy api activity` | Calls made with your tokens and CLI sign-ins (see [The call log](cli-tokens.md#the-call-log)) | — |
| `telepy keys` | Your SSH keys in Telepy and which of them this computer has; `--json` | — |
| `telepy keys add [file]` | Add this computer's key: the Keys page opens with it filled in and you confirm it there; `--name`, `--device <target>` (the device may be offline) | — (`--device`: `tunnels:read`, `ssh:exec`) |
| `telepy keys check <target>` | Hop by hop, whether `telepy ssh` gets in; `--yes` puts your key on the device's list for that account, `--json` | `tunnels:read` (`--yes`: `ssh:exec`) |
| `telepy join` | Add the computer it runs on; asks first (`--yes` skips it), uses sudo where it has to; `--name`, `--via auto\|ssh\|web`, `--no-sudo`. Only adds: a tunnel this account already has here is left alone | `tunnels:join` |
| `telepy join --print` | Make a one-time command that adds a device and print it alone on standard output; `--name`, `--via auto\|ssh\|web`, `--no-sudo`, `--docker`, `--compose`, `--windows` or `--openwrt`, `--wait`, `--json` | `tunnels:join` |
| `telepy join status <id>` / `wait <id>` / `cancel <id>` | Where a join command is; wait until its device is in; cancel one nobody has used; `status --json` | `tunnels:join` |
| `telepy rejoin <tunnel> --here` | The same on this computer, which must be the tunnel's device; asks first (`--yes` skips it), refused over SSH | `tunnels:join` |
| `telepy rejoin <tunnel> --now` | Telepy runs that rejoin on the device itself, through its tunnel (owner only; Linux, OpenWrt and Windows); never retried | `tunnels:join`, `ssh:exec` |
| `telepy rejoin <tunnel> --print` | A command that sets that tunnel up again on its device with its own key (owner only); `--no-sudo`, `--docker`, `--compose`, `--windows` or `--openwrt`, `--wait`, `--json` | `tunnels:join` |
| `telepy rm <tunnel>` | Delete a tunnel for good: lists what goes with it and asks you to type its name; while the device is connected it is cleaned too, and you are asked again if Telepy could not finish looking at it. Shows each step as it happens; Ctrl+C stops the waiting, not the delete. `--yes`, `--keep-device`, `--revoke-apps`, `--json` | `tunnels:delete` |
| `telepy share` | Every tunnel you manage, a line each: who can use it, and how many access requests wait for you; `--json` | `tunnels:read` |
| `telepy share ls [<tunnel>]` | The same, or one tunnel: every person and group, their permission, the accounts they can sign in to and when it ends; `--who <person>` for the tunnels one person can use, `--members` for the people in each group, `--json`. Accounts, ends and groups need `tunnels:share` as well. What couldn't be read is `?`, or `null` with `--json` (where `allowed_target_usernames` is `null`, `expires_at` isn't known either) | `tunnels:read` |
| `telepy share add <tunnel> <who>` | Share a tunnel with a person, or a group as `group:<name>`; `--permission view\|edit\|admin` (default `view`), `--account <name>` (repeatable) or `--no-accounts`, `--for 8h` or `--until <day\|never>`, `--yes`, `--json`. In a terminal, what you leave out is asked on one page | `tunnels:read`, `tunnels:share` |
| `telepy share edit <tunnel> <who>` | Change what they can do, with the same options; what you don't write stays as it is. `--keep-token <name>` keeps a tunnel token of theirs that would stop | `tunnels:read`, `tunnels:share` |
| `telepy share rm <tunnel> <who>` (or `remove`) | Stop sharing with them, after saying what goes with it; `--keep-token <name>`, `--back-to-group` when a group still lets them in, `--yes`, `--json` | `tunnels:read`, `tunnels:share` |
| `telepy share requests [<tunnel>]` | The access requests that wait for your answer, the oldest first: who wants what, for how long and why; `--json` | `tunnels:read`, `tunnels:share` |
| `telepy share approve <number>` | Say yes to one, after showing what it gives and until when. `--for 8h` gives another length than they asked for (`15m` to `7d`); `--yes`, `--json` | `tunnels:read`, `tunnels:share` |
| `telepy share decline <number>` | Say no: what they have stays as it is, and they can ask again; `--yes`, `--json` | `tunnels:read`, `tunnels:share` |
| `telepy share group` (or `group ls`) | The groups you made: who is in them, and which tunnels are shared with them; `--json` | `tunnels:read`, `tunnels:share` |
| `telepy share group add <name> [<person>…]` | Make a group. Nothing is shared by this; `--yes`, `--json` | `tunnels:read`, `tunnels:share` |
| `telepy share group edit <group>` | `--add <person>` and `--remove <person>` (repeat for more), or `--name <name>` to rename it, after showing who gets and loses what on which tunnel. With none of them, a terminal shows everybody to tick; `--yes`, `--json` | `tunnels:read`, `tunnels:share` |
| `telepy share group rm <group>` (or `remove`) | Delete a group, after showing who loses what. The tunnels stay; `--yes`, `--json` | `tunnels:read`, `tunnels:share` |
| `telepy doctor` | Check the server, the sign-in, scopes, expiry, the local ssh tools and the version; `--json` | — |
| `telepy language [en\|zh-TW\|ja\|auto]` | The language telepy speaks to you; without one, a menu (in a pipe, the code of the current one). `auto` follows this computer. No sign-in needed | — |
| `telepy update` | Update telepy; `--check`, `--to <version>` | — |
| `telepy uninstall` | Remove the telepy CLI from this computer after listing everything it put here; your tunnels stay (`telepy rm` deletes one); `--dry-run`, `--yes`, `--purge` (ssh hosts too) | — |
| `telepy completions [shell]` | Print the Tab completion script for bash, zsh, fish, powershell or elvish; without a shell, which line to add where | — |
| `telepy examples [topic\|command\|words]` | Examples by topic (`forward`, `network`…), by command (`lan wake`) or by any words (`copy folder`); without one, the examples by topic to look through, a page each (in a pipe, the topics). A terminal shows them with your own names in place of `<tunnel>` and the like, taken from what `telepy ls` last showed; a pipe gets them as they are. `--output` adds what each example prints. No sign-in needed | — |

</details>

### Exit codes

- `exec` and `run` on a single target exit with the remote command's code. It is 124 when the command timed out and was killed, and 255 when Telepy refused it or couldn't run it.
- With several targets, `exec` exits 1 when any of them failed.
- `ssh`, `scp` and `sftp` exit with OpenSSH's code, or 1 when the key check stopped them before OpenSSH started (the reason is printed).
- `keys check` exits 0 when Telepy finds that ssh gets in now, and 1 when something is in the way. `keys add --device` also exits 0 when the device is offline, the key is on its list and nothing else is in the way. When a key has to be put on a device and the sign-in may not do that (no `ssh:exec`), a script gets 4 without waiting; in a terminal, telepy opens the page where you can do it yourself and waits.
- When `telepy scp` does the copying itself (on a terminal), it exits 1 when something was not copied, 255 when the connection was lost, and 130 after Ctrl+C.
- `telepy sftp` with its own prompt (on a terminal) exits 0 when you leave it, whatever became of the commands in it, and 255 when it couldn't sign in or the connection was lost.
- `rsync` exits with rsync's own code, with or without telepy's progress (20 after Ctrl+C).
- Telepy refusing the sign-in (HTTP 401: the token expired, was revoked or is wrong) exits 3, so CI can tell "replace the token" apart.
- Telepy accepting it but not allowing the request (HTTP 403: a scope, a feature or a permission is missing) exits 4.
- `vpn` exits 0 after Ctrl+C, **5** when someone pressed End on the Live sessions page (you included), and 4 when the connection was closed because access was taken away or the feature turned off. 5 is used for nothing else, so whatever keeps a VPN running can tell "asked to stop" from a failure: a systemd unit with `Restart=on-failure` takes `RestartPreventExitStatus=4 5`, a shell loop stops on them. It only stops for an end that is its own: one that happened at the moment its connection dropped, of a session that lived exactly as long as that connection did. Anything else is a dropped network, and it reconnects.
- Stopping `exec`, `run` or `cp` with Ctrl+C first closes what it had open on the server, then ends by that signal, which a shell shows as 130; pressing it again leaves at once. Under `nohup` they run on when the terminal closes.
- Cancelling the list of devices or accounts (`ssh`, `sftp`, `status`, `vpn`) with Esc or Ctrl+C exits 130.
- `share add` / `edit` / `rm` / `approve` and `share group edit` / `rm` exit 2 when nothing was done because something has to be said first: in a script, that it may do what it lists (`--yes`), or that a group may still let them in (`--back-to-group`). What it would do is printed on standard error. Answering no exits 1, and leaving a list with Esc 130.
- `join --wait` and `join wait` exit 0 once Telepy has logged in through the tunnel, and 1 when the join failed, expired or Telepy no longer knows the command; Ctrl+C exits 130 and leaves the command working. `join` without `--print`, and `rejoin` without `--print` or `--now`, exit 2. `rejoin --now` exits 0 once verified, and 1 when it failed, was refused (offline, platform, login rules) or its outcome can't be told.
- Any other error from Telepy exits 1 and prints the server's message.

## Environment variables

| Variable | What it does |
| --- | --- |
| `TELEPY_URL` | The Telepy server, like `--server` |
| `TELEPY_TOKEN` | An API token (personal or tunnel), like `--token`; for CI |
| `TELEPY_TOKEN_FILE` | A file holding the API token, like `--token-file` |
| `TELEPY_CONFIG_DIR` | The config directory (default `$XDG_CONFIG_HOME/telepy` or `~/.config/telepy`; Windows `%APPDATA%\telepy`) |
| `TELEPY_NO_KEYRING=1` | Keep the sign-in in `credentials.json` instead of the system keyring |
| `TELEPY_SSH_DIR` | Where `ssh` / `scp` / `sftp` write their config and known_hosts (default `~/.ssh/telepy`) |
| `TELEPY_SSH_VIA` | `auto` (default: the SSH port, else the web port), `ssh` or `web`, like `--via` |
| `TELEPY_SSH_KEEP` | Minutes a shell's signed-in connection stays for the next `telepy ssh` (default 5; `0` = never) |
| `TELEPY_NO_UPDATE_CHECK=1` | No daily look for a newer release |
| `TELEPY_NO_KEY_CHECK=1` | Skip the key check before `ssh` / `scp` / `sftp` / `forward`, like `--no-check` |
| `TELEPY_RELEASES_URL` | A mirror of the releases page, for the update check and `telepy update` |
| `TELEPY_RELEASE_KEYS` | Release public keys to trust instead of the built-in ones (for a re-signing mirror) |
| `TELEPY_NO_MASCOT=1` | No Tapi next to `login` and `doctor` |
| `TELEPY_LANG` | `en`, `zh-TW` or `ja` for this run, over the saved choice and even in a terminal that may not show the characters |
| `TELEPY_PLAIN=1` | Always the stable format scripts read, even in a terminal; same as `--plain` |
| `NO_COLOR` | No colour, Tapi included (`--color` wins over it) |
| `CLICOLOR=0` | No colour either |
| `CLICOLOR_FORCE=1` | Colour even into a pipe or a file, like `--color always` |
| `FORCE_HYPERLINK=1` / `0` | URLs as clickable links even in a terminal telepy doesn't recognise / never |
| `CI` | When set, no update check |
| `TELEPY_VERSION` | At build time: the version to stamp into the binary |

## Troubleshooting

Start with `telepy doctor`:

```sh
telepy doctor                              # server, sign-in, scopes, expiry, ssh / scp / sftp
```

It checks the server, your sign-in, its scopes and expiry, the local `ssh` / `scp` / `sftp`, the port settings, and whether a newer telepy is out.

- **macOS won't open the binary.** That happens after a browser download. Run `xattr -d com.apple.quarantine telepy` once.
- **`ssh`, `scp` or `sftp` can't start.** They need the system's OpenSSH client on your PATH.
- **"cannot reach …".** The line says why: there is no such name, nothing is listening there, no answer in time, the certificate isn't trusted, or that port doesn't speak https. The line under it says what to check. `telepy doctor` gives the same reason for the server you signed in to.
- **"something in front of Telepy answered with a web page".** The answer came from a proxy or another site, not from Telepy; its title is in brackets. With a 502, 503 or 504, Telepy is usually restarting: try again in a moment. If it stays, look at the proxy.
- **401.** telepy says which sign-in was refused (the token from `TELEPY_TOKEN`, the stored token, your browser sign-in) and how to replace it.
- **`Permission denied (publickey)`.** Run `telepy keys check <tunnel>[@account]`: it says which hop turns the key away (Telepy doesn't know it, it expired, it isn't on the device for that account, step-up…) and fixes what it can with `--yes`. It looks at the device's key file as it is now, so a key added or removed there by hand counts at once; a removed one that Telepy had installed is put back. When it can't be sure, because it can't look or because the device has more than one key file, it says so and puts nothing back; after a look that failed, the next one is ten seconds later at the earliest. `telepy ssh` runs the same check first. In the web, the tunnel's **SSH config** dialog ("Make sure your key gets you in") shows which accounts a key of yours is on by Telepy's records, but not whether that key is on this computer.
- **ssh warns "connection is not using a post-quantum key exchange algorithm".** OpenSSH 10.1 and newer print three lines like this when the SSH server they end up talking to has no post-quantum key exchange. With Telepy that server is the device's own, not Telepy: Telepy's SSH port has one, and the warning is about the last stretch, from your computer to the device's sshd. OpenSSH 9.0 or newer on the device ends it (also check that its `KexAlgorithms` doesn't leave those algorithms out). `telepy vpn` replaces the three lines with one that says so. It is a warning, not an error: the connection works and is encrypted as it always was.
- **`telepy vpn` says "DNS server … can't be asked through the device".** A lookup your computer sent to that DNS server went into the VPN, and the device could not get an answer from it. The rest of the line says what happens next: the server stays on your own network (it was your own network's), the device looks names up itself, or nothing can be done and names asked of that server won't resolve. In the last case, set a DNS server the device can reach, or give the device Telepy's carrier (set its service up again the automatic way), which carries DNS as UDP from the device.
- **Neither of Telepy's ports can be reached.** telepy says what each one answered. A network that only lets HTTPS out still reaches the web port, so when both fail the server itself is usually down or unreachable from here: `telepy doctor` checks the server. With `--via ssh` or `--via web` only that port is tried.
- **403 `token_scope`.** The token lacks the scope this command needs (see [Scopes](cli-tokens.md#scopes)). Create a token that has it, or sign in again with `--scope`.
- **403 `token_route`.** That endpoint isn't open to tokens at all: your account, two-step settings and the tokens themselves are managed in the web only.
- **404 for a tunnel you can see in the web.** The token is limited to other tunnels.
- **403 `feature_disabled`.** An admin turned that feature off for you, and your tokens get the same answer as the web.
- **A tunnel refuses your token or `browse`.** It asks for step-up. Tokens and scripted browsers can't confirm it's you, so use the web for that tunnel.
- **Everything is refused after your account was disabled.** Tokens and CLI sign-ins are suspended, not revoked. They work again once an admin enables the account.
- **`exec` stops at a command rule.** A rule holds the command for approval. Add `--wait-approval` to keep waiting (up to 10 minutes).
- **`telepy update` can't replace the binary.** In a folder only an admin can change (`/usr/local/bin`) it goes through sudo for the last step, so it needs a terminal to ask for your password in and an account that may use sudo; in a script, run `sudo telepy update`. If it downloads first and then says `can't write to /usr/local/bin`, your telepy is from before it could ask: run `sudo telepy update` once. Installed with `cargo install` or Homebrew? Update with those.
- **"Only admins can see other people's API activity."** Leave out `--all` / `--user` to see your own.

## For maintainers: release builds

<details>
<summary>How a GitHub release builds, signs and attaches the CLI</summary>

Publishing a GitHub release (`gh release create v3.0.0 …`) runs `.github/workflows/release-cli.yml`:

1. The five targets are built from that tag, with `TELEPY_VERSION` set to the tag without its `v`.
2. Each build is smoke-tested: `telepy --version` and `telepy-carrier --version` must print that version. The carriers for 32-bit ARM routers, which are built along with them, run under QEMU for this. Only the Intel Mac build isn't run.
3. The files are attested and attached to the release with their `.sha256` files.
4. The server's three images are built for amd64 and arm64 and pushed to `ghcr.io/natlee/telepy-server`, `-frontend` and `-kasm-browser` as the version without its `v` ([Installing a server](./install.md) uses them). The installer `install.sh` and the bundle it downloads, `telepy-server.tar.gz`, are attached too.
5. A `SHA256SUMS` covering all of it is added, signed with the `RELEASE_SIGNING_KEY` secret (an OpenSSH ed25519 private key). Without that secret the release job fails.

You can also run the workflow by hand from the Actions tab. With a tag, it (re)attaches the files to that existing release. Without one, it is a trial build whose files stay as the run's artifacts.

It takes the tag through today's steps, so a tag from before `v2.24.0` can't be built this way: it lacks something a step needs (`telepy-carrier`, or Wintun for Windows). Every Telepy release from `v2.8.0` on carries the CLI built from it, and there are no separate CLI tags.

</details>
