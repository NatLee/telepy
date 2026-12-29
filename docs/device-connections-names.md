# What Telepy leaves on the device

<p align="center"><b>English</b> | <a href="./device-connections-names.zh-TW.md">繁體中文</a> | <a href="./device-connections-names.ja.md">日本語</a></p>

Part of [How the backend reaches devices](./device-connections.md). This page covers the names Telepy gives what it installs on a device: the install id, the survey of what is there, renaming a service without going offline, several people and servers on one machine, and extra copies.

## Names on the device

### Why the names changed

Some things on devices used to carry a person's or a server's name:

- a hand-written migration script's `telepy-natlee.service`, `info.natlee.telepy` and `telepy_natlee_known_hosts`;
- the tunnel name in the one-command join's unit description;
- `telepy-tunnel.service`, shared by every tunnel, so two tunnels on one machine overwrote each other;
- `~/.ssh/telepy_known_hosts`, so a second server joining overwrote the first one's host key.

Seeing `telepy-natlee` on someone else's machine tells them who runs the server. And Telepy didn't know what had been installed, so on delete it could only guess.

### The install id

Each tunnel draws a random 8-character id the first time it needs one, from `[a-hj-km-np-z2-9]`. It is unique across the site and deleted with the tunnel. Every name on the device comes from it:

| What | Name |
|---|---|
| systemd unit (system, `--user`, or the autossh service) | `telepy-<id>.service` |
| launchd job | `com.telepy.tunnel.<id>` |
| Settings | `~/.ssh/telepy-<id>.install` |
| Launcher | `~/.ssh/telepy-<id>.sh` |
| Host keys | `telepy-<id>.known_hosts` |
| Web-port carrier | `telepy-<id>-ws.bin` or `-ws.py` |
| Docker container | `telepy-<id>` |

The unit's description says only `Telepy reverse tunnel <id>`.

On Windows the one-command join uses the same id: the launcher is `~\.ssh\telepy-<id>.ps1` (it holds the values itself; there is no `.install` file), started by the scheduled task `\Telepy\telepy-<id>` or the Run value `Telepy tunnel <id>`, and the web-port carrier is `~\.ssh\telepy-<id>-ws.exe`. The gateway's host keys go into one `~\.ssh\telepy_known_hosts` under each server's own `HostKeyAlias`, so a second server's join keeps the first one's lines.

- The id holds no user, domain or tunnel name, so renaming a tunnel doesn't touch the device. Searching for the id on the tunnels page finds the tunnel.
- It is random rather than a hash: without a record you couldn't get back to the original name anyway, and a hash would change with `SECRET_KEY`.
- The `telepy-` prefix stays so the device's admin can tell what it is. A service of unknown origin that keeps dialling out over SSH looks a lot like malware, which is not the first impression you want to make on someone else's admin.
- The ssh command still names the server it connects to (`telepy-<id>@<domain>`, `HostKeyAlias`), because the connection needs it.

### One file holds the settings

Every value of an install is in one place: `telepy-<id>.install`, a plain `KEY=VALUE` file next to the key. The server's address and port, the key, where the forward leads, the keepalive, the web address for the web port: each is written once, there.

The other files hold none of them:

- **The launcher** (`telepy-<id>.sh`) is the same file, byte for byte, on every machine. It reads the settings file next to it and starts the SSH client. The file is read, never executed: a value is taken as it is written, with no quoting and nothing expanded.
- **The service file** (systemd unit, launchd plist, procd init script) only says "run the launcher" and under which account. Without a service manager the launcher is its own loop, started from an `@reboot` crontab line.

So to change something by hand, edit the settings file and restart the service. The file is in two parts: the lines above `This machine's` are rewritten by Telepy on its next reinstall, the ones below are kept (an extra ssh option, your own ProxyCommand or jump host, a proxy).

The launcher also answers a few questions:

| Command | What it does |
|---|---|
| `sh telepy-<id>.sh show` | Prints the command it would run, and stops. A proxy's password is masked. |
| `sh telepy-<id>.sh try` | Runs that command once in the foreground without the forward, to see why it fails. |
| `sh telepy-<id>.sh uninstall` | Stops the service and removes this install's files. At a terminal it then asks about the key and Telepy's line in `authorized_keys`, which otherwise stay (`--keys` removes both, `--keep-keys` keeps both). |

A few rules it keeps:

- Whoever runs the launcher owns it. Root refuses to run a launcher or settings another account can change, so a system service drops to the tunnel's account first, and `uninstall` is run by that account (it asks for sudo itself for the system file).
- The settings hold no key, password or token. The one exception is a proxy address that carries a password; it stays on the device, and Telepy never reads it back.
- The file is named `.install`, not `.conf`: an `Include *.conf` in someone's `~/.ssh/config` would make ssh read it as ssh configuration and fail on the first line.
- The tunnel's client logs in as `telepy-<id>`. That is how Telepy knows which install opened a connection.
- When the settings file is gone, the loop stops by itself instead of retrying a tunnel that no longer exists.

Installs made before this keep working as they are: their values are still in the service file, a small wrapper and an uninstall script. Telepy reads both layouts, and a rename, a switch or a re-run of the join writes the new one.

To move one over without changing anything else, use **Update the files** under "On the device" (or `POST …/device-install/update`; the button appears when the last survey found the earlier layout). A new service under a new install id connects first, with the same account, server, port and route: your own ProxyCommand or jump host, the helper and its address, a proxy all stay. The old one is removed only after Telepy has logged in through the new one, the same handover a rename uses. An install run by Dropbear's `dbclient` is updated this way too; switching how it connects is not offered for it from the web app (run the join on the device again for that).

### Surveying what is installed

The removal script that delete uses also has a survey mode. It changes nothing and only reports what it finds: unit and plist paths, loops, running ssh processes and their owners, crontab lines, containers, keys and known_hosts files.

The result is stored and refreshed:

- after a verified one-command join;
- in the daily device check, when the device was never surveyed or the last survey is older than 7 days;
- when you click "Check again" under "On the device" on the tunnel page's Device to Telepy tab.

On Windows the survey lists what runs the tunnel too: services, scheduled tasks, Run values, startup items, the PowerShell loop and its ssh, the carrier, containers and the tunnel's key. A rename or a tidy isn't planned there; switching the way in is, for the one-command join's task that starts at boot (see the gateway page). The Windows join uses one key per account, so another Telepy server's tunnel may use the same key: it is told apart the same way as below, by its port and the host keys it pins, and left alone with its key.

What the survey copes with:

- **Files the login account can't read**: a unit running as root often keeps its key in `/root/.ssh`, which an account like `ubuntu` can't read. When the login account has `sudo -n`, keys, units and loop scripts are read with `sudo -n cat` / `test -f` / `ssh-keygen -y -P ''` (read-only, each file asked once).
- **Services that name no key**: when a command names no key file, explicitly dials this gateway's port and has a `-R`, it is matched against the running account's default keys (`~/.ssh/id_ed25519`, `id_ecdsa`, `id_rsa`…). The running account is the process owner, the unit's `User=`, the plist's `UserName`, root for a system unit that names none, or else the login account. A default key is that person's own file, so delete never removes it.
- **launchd plists**: a plist puts each argument in its own `<string>`, so they are joined into one line before matching. Otherwise neither `-p` nor `-i` could be read.
- **OpenWrt**: procd init scripts (`/etc/init.d/*`, looked at only when `/etc/rc.common` exists) and lines in `/etc/rc.local` are recognised by the same rules. On delete an init script is disabled, then stopped and removed by the stop script; from rc.local only that line goes.
- **Dropbear's command limit**: OpenWrt routers often run Dropbear, which refuses an exec command over 9000 characters, and this script is 25 KB. Scripts over 6000 characters are sent in pieces (`printf >> <temp file>`), then one last exec runs the file and deletes it. Any sshd accepts that, and it also runs under BusyBox ash (Alpine).

### Leaving other servers alone

The same key may serve two Telepy servers, and matching by key alone once took down the other server's unit too. So Telepy checks which server a file, command line or container dials:

1. **The port.** It names a port (`-p N`, `'-p' 'N'`, `Port=N`, `SSH_REMOTE_PORT=N`, `--server host:N`) and none of them is this gateway's `REVERSE_SERVER_SSH_PORT`: another server's.
2. **The host keys it pins**, when the port is this gateway's or none is named. Two Telepy servers can share a port (both on the default) and even a name, but never a host key. When every key it pins can be read and none of them is this gateway's, it is another server's. The keys come from the known_hosts files it names (`UserKnownHostsFile`, the built-in client's `--known-hosts`; with a `HostKeyAlias`, only that alias's lines), the built-in client's `--host-key`, the lines a downloaded connection script carries in itself, the known_hosts a container mounts, and for Dropbear's dbclient the account's own `known_hosts` line for that host.

Either way it is kept (`kept other-server`): delete, survey and rename all skip it, and a key it uses stays, also when all that is left of that server is a crontab or `/etc/rc.local` line.

Host keys only ever add to what the port says. A known_hosts file that several servers share never makes another server's service look like this one's. What cannot be read for sure is no evidence, and the port alone decides, as before: a path with a token Telepy does not expand, a file the login account may not read, a certificate authority line. A different host name alone proves nothing either, since a device may reach the same server by an address or an older name.

One consequence: after the gateway's host keys are replaced, a leftover that still pins the old keys reads as another server's and is kept and reported, not removed.

### Renaming without going offline

A name Telepy didn't give (made by hand or by a migration script, such as `telepy-natlee.service`) is marked "To change", with a "Service name to change" chip in the tunnel list. "Rename on the device" replaces it with private names.

The catch: the rename itself travels through this tunnel, and stopping the old service first would be sawing off the branch you're sitting on. So the new service connects first, and the old one goes only after that:

1. **Plan**: survey again and work out a plan from the running ssh (its `-i`, `-p`, `-R` target, `user@host`, ProxyCommand) and the old services. The same method as before: a systemd system unit stays a system unit with the original `User=`; `--user` units, LaunchAgents and loops run as the account that runs them now; system level needs root or `sudo -n`. The same key, server, port and forward target, with known_hosts rewritten to this gateway's host keys. Anything that blocks the plan (Windows, needs root, a command it can't parse, a relative key path…) is explained in the web UI.
2. **Arm a handover**: for a while, a second connection of the same tunnel isn't refused, provided it is the new service's. The new service logs in to the gateway as `telepy-<install id>` (the plain `telepy` still works for everything installed earlier), and only a connection that carries this handover's install id qualifies. Its forward is recorded as a standby and answered with success, so the new ssh's `ExitOnForwardFailure` doesn't make it quit. The forward stays on the old connection (event `standby_forward`). Anything else on the device that happens to reconnect meanwhile, such as an older copy of the service with the same key, is refused as usual. It used to be taken for the new service, and then both the old and the new one were removed.
3. **Install** over the old connection: files are written beside the old ones and then renamed, and the new service starts.
4. **Wait** for the standby to show up (45 seconds by default), then log in once through it.
5. **Switch**: the forward moves to the new connection (event `handover`). The old connection is still alive but no longer carries the tunnel. It stays as the way back: if the new connection drops before the old service is stopped, the forward returns to it, so the tunnel is never left with nobody carrying it. From here until the rename is over, the tunnel's port only accepts connections that carry the new install id, so nothing else on the device can slip in while the new service reconnects.
6. **Remove the old service** over the **new** connection, with the same search delete uses, except that everything named after the id is skipped and the key stays. The old unit, plist, loop, crontab line, old known_hosts (if nothing else uses it) and old uninstall script go; the stop script runs in the background as usual.
7. **Confirm**: the old connection is gone, the forward is still on the new one, and no other connection turns up within 13 seconds (which would mean something is restarting the old service). Then survey once more (event `service_renamed`).

If any of steps 2–5 fails, Telepy removes what it just installed, over the old connection, and disarms the handover. The old service was never touched and the tunnel stayed online the whole time. If the old connection happens to drop midway, the standby takes over on its own, so that doesn't take the tunnel offline either.

The one cost: when the old connection closes, open web terminals and file managers on this device reconnect once, because their channels were on the old TCP connection.

Two kinds of names don't need this:

- **Telepy's own earlier names** (the one-command join's `telepy-tunnel-<n>.service` / `com.telepy.tunnel.<n>` / `telepy-tunnel-<n>.sh`, autossh's `telepy-tunnel.service`, the container `telepy-tunnel`) carry no person's name, and delete recognises them. They show as "Earlier Telepy name", and renaming them is optional ("Rename anyway").
- **A line in `/etc/rc.local`** can't be replaced by Telepy (the rename answers `unsupported`). Rename it by hand, or run the one-command join again, which installs it under the private name. OpenWrt's init scripts, on the other hand, are renamed like any other service.

### Several people and servers on one machine

- Different Telepy accounts can't point tunnels at the same machine (see [One owner per machine](./device-connections-identity.md#one-owner-per-machine)).
- Different OS accounts, or connections to different servers, used to collide on shared names: `telepy-tunnel.service`, the container `telepy-tunnel`, `/etc/ssh/telepy_known_hosts`, `~/.ssh/telepy_known_hosts`, and `telepy-tunnel-<n>` named by tunnel number (which two servers with a copied database share). All of them are named by the install id now.
- One OS account connecting to two servers **with the same key**: on delete, `telepy_tunnel_*` in the install's folder (`~/.ssh`, or the `--ssh-dir` it was installed with) stays as long as something that dials the other server (a unit, a script, a container, a running ssh) uses it (`kept key … another server`). The one-command join's loop stops only its own ssh, matched by its known_hosts file rather than by the key.
- The survey reports things that dial another server as `kept other-server "<file or ssh> (port N)"`, and a shared key as `note key-shared <path>`. The Device to Telepy tab's "Who this device connects to" diagram draws one row per server from them.

> [!NOTE]
> If you copy the whole database to run a second server, the install ids are copied too, so what the two servers install on the same device gets the same names.

### Cleaning up on delete

- Delete recognises the new names' unit, launchd label, launcher, settings file, carrier files and `telepy-<id>.known_hosts`, in whichever folder the install keeps them (a join run with `--ssh-dir` puts them outside `~/.ssh`; the folder is found from the line that starts the launcher). An earlier install's loop, wrapper and uninstall script go the same way.
- A known_hosts file is deleted only when no unit, plist, loop, `~/.ssh/config` or CLI config still uses it. A device is often someone's laptop too, and `~/.ssh/telepy_known_hosts` may belong to that laptop's ssh config.
- When the one-command join is re-run and finds an install of the same tunnel under an older name (`telepy-tunnel-<id>`), it puts the new service in place first and only then stops and removes the old one: if the new one cannot be installed, or its service manager refuses it, the old one goes on carrying the tunnel untouched. One with the same number that connects to another Telepy server is left alone, and the join says so.

### Extra copies

A name alone can't tell "a name a person chose" from "another install id": `telepy-natlee` looks like an id too. This came up on a real router. A survey flagged an init script as a name to change, but it was really left over from a deleted tunnel, and the rejoin had written the new key into the **same** key file. So the leftover used exactly the new tunnel's key, and after a reboot both would start and fight over the tunnel.

So Telepy asks three questions, and only the last one is about the name:

1. **Is it this tunnel's?** It uses this tunnel's key and dials this gateway.
2. **Which one is running?** When every ssh the survey saw is the one named after the install id (its command line carries `telepy-<id>.known_hosts`), every other service or container of the tunnel is an **extra copy**, whatever it is called. It isn't a name to change, and a rename answers `extra`.
3. **Does the name give a person away?** Only names made from the install id are private. When a tunnel is deleted, its id, name and owner go into a ledger, and new ids never reuse them. A `telepy-<x>` or `com.telepy.tunnel.<x>` in a name is marked as left over from that deleted tunnel only when it matches the ledger, and the tunnel's name is shown only to the same owner. Telepy's earlier standard names are a fixed list.

"Remove the extra copy" on the Device to Telepy tab (or `POST …/device-install/tidy`) needs no handover, because the extra copy isn't the one connected:

1. Survey again. There has to be an extra copy, the device can't be Windows, and a system-level copy needs a root login.
2. Over the **current** connection, run the same cleanup as a rename: everything named after the id is skipped and the key stays. An init script is disabled, then stopped and removed by the stop script, and of the known_hosts files only the one that copy used goes with it.
3. Watch for 13 seconds: the connection stays, the forward doesn't move, and no other connection turns up.
4. Survey again to confirm (event `service_extra_removed`; `service_extra_unfinished` when part of it is still there, something starts it again, or the device could not be looked at).

The removal script also scans `~/.ssh/telepy-*.sh`. A loop that dials this server with this tunnel's key counts as this tunnel's even when it isn't running, so a dormant loop left behind by a deleted tunnel is found too.
