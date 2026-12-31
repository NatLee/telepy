# One-command device join

<p align="center"><b>English</b> | <a href="./device-join.zh-TW.md">繁體中文</a> | <a href="./device-join.ja.md">日本語</a></p>

Adding a Linux machine, a Mac, an OpenWrt router or a Windows PC to Telepy takes one line. You paste it on the device, and a small script looks at what the device has, sets up a key and a reverse tunnel that runs as a service, and only calls it done once Telepy has really logged in through that tunnel.

The device only ever dials out to Telepy, so nothing is opened on its router. The command works once, expires after 30 minutes, and can only add a device to your own account.

![Why a reverse tunnel: without Telepy, the device dials out, you come in through the tunnel](images/en/setup-story.gif)

This page walks through running it, what it leaves on the device and how to remove it, then the special cases: OpenWrt and Dropbear, devices without a usable SSH client, networks that block the SSH port, and compat mode. If it has already failed on you, jump to [When it fails](#8-when-it-fails).

Windows has a command of its own, a PowerShell script that does the same steps with Windows' own OpenSSH: see [Windows](#1c-windows).

## 1. Run it

### Get the command

1. Go to **Tunnels → Create Tunnel** and keep **One command** selected. It's the default.
2. Under **Where will the tunnel run?**, pick the device: Linux, macOS, OpenWrt, Windows, **Docker / Compose** or another Unix / NAS. Each has its own command, and some have one more question:
   - **Linux and macOS: with or without sudo.** **With sudo (recommended)** installs a system service that keeps the tunnel up after logouts and reboots, and Telepy logs in as the account that ran sudo. **Without sudo** installs a user service, which may stop when you log out.
   - **Docker: Docker or Docker Compose.** See [Docker and Docker Compose](#1d-docker-and-docker-compose).
   - **OpenWrt and Windows** have nothing to choose. OpenWrt gets a command for root that needs neither curl nor sudo ([below](#4-openwrt-and-dropbear)), Windows one for PowerShell ([Windows](#1c-windows)).
3. Optionally give the device a name. Under **Your SSH keys on this device**, **Install my keys** puts your personal keys on the device as soon as it connects, so you can ssh in from your own computer.
4. There is nothing to choose for how the device reaches Telepy: it is always **automatic**, the SSH port first and the web port when that is blocked. See [Networks that block the SSH port](#5-networks-that-block-the-ssh-port).
5. Click **Create the command**, copy it and paste it on the device. The page follows along.

Picked the wrong device? **Change** next to the command swaps it for another kind. It stays the same ticket, with the same time left.

On Linux and macOS the command looks like this. Copy the real one from the page:

```sh
curl -fsSL '<telepy>/api/join/install.sh' | sudo sh -s -- --token tpj_… --auto
```

**Other ways to run it** has two more. **Download, check, run** is for routers and serial consoles, where a paste can lose characters: the file is downloaded first and checked with `sh -n` before it runs. The `wget` variant is for machines without curl.

**View the script** shows exactly what will run, if you'd like to read it first. Pasting the script's own text into a terminal is not supported.

### Test first with `--check`

`--check` does everything up to the registration and uses no token. It reports which shell, HTTP tool, SSH client and service manager it found, checks this machine's SSH server and host key with a strict handshake, and checks that it can reach Telepy's gateway, including whether SSH keepalives work on this build. It writes no files and registers nothing.

The page has it under **Test first without using the command**:

```sh
curl -fsSL '<telepy>/api/join/install.sh' -o /tmp/telepy-join.sh && sh /tmp/telepy-join.sh --check
```

### When the SSH server is missing

Telepy logs in through the device's own SSH server, so the script needs one. When nothing at all answers on the SSH port (the connection is refused, or nothing listens there), it says what is missing, why, and the exact commands, then asks:

```text
Missing: an SSH server (nothing answers on port 22 and none is installed): OpenSSH's server, from apt
  Why: Telepy logs in to this machine through its own SSH server; it is one more service that listens for logins.
  The commands: sudo apt-get update && sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y openssh-server && sudo systemctl enable --now …
  This runs with sudo, which may ask for your password. By default it listens on port 22 on every network interface, …
Run them now? [Y/n]
```

- Enter or `y` runs them; the script then looks at the SSH server again and carries on.
- `n` stops, and nothing is installed. The commands stay on the screen for you to run.
- With no terminal to ask on (automation, or `ssh host 'curl … | sh'` without `-t`), it doesn't ask and never assumes yes: it stops with the commands. Add `--yes` to the join command to install without asking.
- A server that is installed but not running is only started. When Dropbear is what the device has, that's the one; OpenSSH is never offered next to it. A server running on another port is left alone: pass `--ssh-port`.
- It installs only through package managers it knows (apt, dnf / yum, zypper, pacman, apk, opkg; on OpenWrt, Dropbear). Elsewhere, and on a Mac (Remote Login), it only says what to do.
- `--check` only reports what it would offer.

Telepy needs no open port for that server: the tunnel brings its logins in from 127.0.0.1, so a firewall may keep port 22 closed.

### What happens on the device

The script goes through seven steps, and at each one it prints what it found and why it chose what it did:

1. Looks at what the device has: shell, HTTP tool, SSH client, SSH server and service manager.
2. Reads this machine's SSH host key and verifies it with a strict handshake.
3. Checks that the Telepy gateway answers, pins its host key and tests keepalives.
4. Creates the tunnel key and registers the device with the one-time token.
5. Adds Telepy's service key where this SSH server reads keys. It only appends, and only once.
6. Installs the tunnel as a service and starts it.
7. Waits until Telepy has logged in through the tunnel.

Steps 1–3 happen before the token is used, so a problem there costs you nothing.

![A device running the one command; the page follows each step](images/en/join-live.gif)

The page follows along: waiting, registered, tunnel connected, Telepy logged in. Telepy itself only sees the registration, the tunnel and the login; everything before that is printed on the device.

At the end the script reports five states separately: files installed, starts at boot, process running, tunnel connected, login verified. It only says Done once Telepy has really logged in.

It waits about two minutes for that login. The wait is counted in rounds of a loop (60 × 2 s) rather than by the clock, so a router whose clock time-travels a few years when NTP catches up after boot neither waits forever nor gives up at once.

### What it looks at

The script assumes nothing: no bash, no GNU tools, no python, no curl, no full OpenSSH. Instead it checks:

- **Shell**: BusyBox ash, bash, dash or plain sh. The script is plain POSIX sh (tested on BusyBox ash), so this is only reported.
- **HTTP tool**: `curl`, then `wget` (one that supports `--post-data`), then `uclient-fetch`.
- **SSH client**: a real OpenSSH first, else [Telepy's built-in client](#1b-the-built-in-ssh-client-telepy-carrier-tunnel), else Dropbear's dbclient. On OpenWrt, an OpenSSH that came as a package gives way to the built-in client ([why](#4-openwrt-and-dropbear)). `--client openssh|builtin|dbclient` forces one.
- **SSH server**: who listens on the SSH port, on which address, and what it is.
- **Host key**: every candidate it can find, each one verified against the server that is listening right now.
- **Where keys go**: the file this SSH server really reads for that account.
- **Service manager**: procd (root on OpenWrt), systemd (system or `--user`), launchd, else a background loop with an `@reboot` crontab entry. After installing, it checks again that the service runs and is enabled.
- **Storage**: it warns when the key directory is on tmpfs or ramfs, which a reboot wipes (OpenWrt's `/tmp`, for example). Pass `--ssh-dir` then.
- **Package manager**: opkg, apk, apt, dnf, yum, zypper, pacman, brew or pkg. It is only used to phrase "X is missing" as a command you can copy on this machine; the script installs nothing itself.

<details>
<summary>How each check works, and why it doesn't take the obvious shortcut</summary>

- **Shell**: the first line of `sh --help` mentioning BusyBox means ash; otherwise bash, dash or sh. The script never branches on the shell.
- **HTTP tool**: stock OpenWrt has no curl, and its `wget` is really uclient-fetch: no `--header`, no visible status code, and no body kept on an error. So the device endpoints accept `?soft=1` (always 200, with the real status on the first line as `STATUS=<code>`), and the registration ignores the Content-Type.
- **SSH client**: `-V` runs on both `ssh` and `dbclient`. `OpenSSH_` means OpenSSH, `Dropbear` means dbclient; `command -v ssh` succeeding proves nothing. dbclient comes last: it has its own key format and pins the gateway in the account's shared `~/.ssh/known_hosts` (see [OpenWrt and Dropbear](#4-openwrt-and-dropbear)).
- **OpenSSH options**: every option the tunnel will use is parsed once with `ssh -G`, so an unknown option fails now instead of after the connection is up.
- **dbclient options**: for an unknown `-o`, dbclient prints one `Ignoring unknown configuration option` line and then runs normally with exit 0 (measured on 2022.82), so its exit code can't be trusted. Instead `dbclient -o help` must list `ExitOnForwardFailure` (Dropbear 2016.73 or newer), and `-h` must show `-K` and `-R`.
- **Key tool**: OpenSSH uses `ssh-keygen`; the built-in client uses `ssh-keygen` when it is OpenSSH's, else `telepy-carrier keygen` (ed25519, OpenSSH format, mode 0600, `.pub` next to it); dbclient uses `dropbearkey`.
- **SSH server**: `/proc/net/tcp` shows who listens on that port and on which address. The banner comes from `nc -w 3` (`SSH-2.0-dropbear_2022.82`, `OpenSSH_9.6`), else from the `remote software version` line of `ssh -v`. A Dropbear bound only to the LAN interface (`option Interface 'lan'`) doesn't answer on 127.0.0.1, so the host-key check and the tunnel's target, `-R 0:<address>:<port>`, both use that LAN address instead.
- **Host key**: a key file existing doesn't mean it belongs to the server listening now, so every candidate is tested. The candidates are root's `dropbearkey -y /etc/dropbear/*_host_key`, `/etc/ssh/ssh_host_*_key.pub`, only when none of those match `ssh-keyscan` (OpenSSH 9.8 and later refuses an address for a while after too many connections without a login, and a scan alone makes several; without `-T`, which prints no key at all on builds with the ppoll bug from [compat mode](#6-compat-mode)) and, last, OpenSSH learning it once over loopback with `accept-new`.
- **Host key, the test**: each candidate gets one handshake with `StrictHostKeyChecking=yes` and a known_hosts holding only that key, and counts only if the handshake gets as far as `Permission denied` (or logs in, on a server that asks this account for nothing).
- **Host key, built-in client**: the check is `telepy-carrier tunnel --probe --host-key '<that key>'`, a full key exchange that trusts only that key and offers none of its own. Without ssh-keyscan, the same probe reads the key over loopback first.
- **Nothing passes**: the message then says whether the server answers but its key can't be read, or nothing is listening. It no longer tells you to install openssh-server.
- **Where keys go**: `~/.ssh` is only a guess. OpenWrt with Dropbear and root reads `/etc/dropbear/authorized_keys` (an OpenWrt patch). OpenSSH, where `sshd -T` is readable, reads the first `AuthorizedKeysFile`, with `%h` and `%u` expanded. Otherwise it's `~/.ssh/authorized_keys`. `--authorized-keys` overrides.
- **Service manager**: procd when root, `/sbin/procd` is running and `/etc/rc.common` exists. The checks after installing are procd `running` / `enabled`, `systemctl is-active` / `is-enabled`, `launchctl print`, and `pgrep` plus the crontab contents.
- **Storage**: the filesystem under `--ssh-dir` is looked up in `/proc/mounts`.
- **Package manager**: picked by what is on the PATH, like tailscale's install script, not by the distribution's name. Hints look like `opkg install dropbear && /etc/init.d/dropbear start` or `apk add openssh-client openssh-keygen`.
- **Timeouts**: `timeout` when present. Without it (stock OpenWrt, macOS) the script uses its own watchdog: the command runs in the background and is killed on a timer. The watchdog's own output is closed, or a `$(...)` around it would wait for it.

</details>

<details>
<summary>All options of the script</summary>

| Option | What it does |
|---|---|
| `--token TOKEN` | The join token from Telepy. Required unless `--check`; works once |
| `--token-file FILE` | Read the token from a file instead; the file is removed once read, and the token never appears on a command line |
| `--check` | Preflight only; uses no token |
| `--user NAME` | The account Telepy logs in to. Default: the user who ran sudo, else the current user |
| `--ssh-port PORT` | Port of this machine's SSH server. Default: detected, else 22 |
| `--ssh-host ADDR` | Address the SSH server listens on. Default: detected |
| `--authorized-keys PATH` | Where this SSH server reads the account's keys. Default: asked from the server |
| `--client openssh\|builtin\|dbclient` | Which SSH client runs the tunnel |
| `--service procd\|systemd\|launchd\|loop` | How the tunnel is kept running. Default: what the machine has |
| `--no-service` | Same as `--service loop` |
| `--name NAME` | Tunnel name: letters, digits, `.`, `_` and `-`, not digits alone, not an IP address, and not a name on the server's list. Default: the name set in Telepy, else the hostname |
| `--auto` | The default: the SSH port first, the web port when it is blocked |
| `--via-ssh` | The SSH port only |
| `--via-web` | The web port only (SSH inside a WebSocket) |
| `--carrier auto\|binary\|python` | The web-port helper. `auto` (default) = the prebuilt `telepy-carrier`, else python3 |
| `--compat-no-server-alive` | Force compat mode (TCP keepalive instead of SSH ServerAlive) |
| `--no-compat` | Never switch to compat mode automatically |
| `--ssh-dir DIR` | Where the key, known_hosts, install record and uninstall script go. Default: `~/.ssh` |

</details>

## 1b. The built-in SSH client (`telepy-carrier tunnel`)

Some devices have an SSH server but no SSH client that can work with Telepy, and used to need `opkg install openssh-client`:

- Stock OpenWrt only has Dropbear's dbclient, whose stock build couldn't finish a key exchange with Telepy's gateway until December 2026 ([why](#dropbears-client-and-telepys-gateway)).
- Some ssh builds time out as soon as ServerAliveInterval is set ([compat mode](#6-compat-mode)).
- dbclient can't read OpenSSH-format keys either.

Now the prebuilt `telepy-carrier` can run the reverse tunnel itself. It's the same small binary that carries SSH over the web port.

- **When it's used**: when there is no real OpenSSH client, or on OpenWrt only one that came as a package, and Telepy has a `telepy-carrier` for the device's CPU. The script downloads it from Telepy and checks it against its sha256. `--client builtin` asks for it explicitly.
- **Where it exists**: Linux on x86-64, aarch64, armv7 and armv6, and macOS. MIPS routers (the GL-AR750S, for example) have none: there dbclient runs the tunnel (its key is ed25519, which its `dropbearkey` must be able to make), or the OpenSSH client when it is installed.

The service runs a line like this:

```sh
~/.ssh/telepy-<id>-ws.bin tunnel --identity ~/.ssh/telepy_tunnel_ed25519 --known-hosts ~/.ssh/telepy-<id>.known_hosts \
    --user telepy --server <ssh host>:<port> [--ws wss://<host>/ws/gateway/] --no-proxy --forward 0:127.0.0.1:22 --keepalive 30
```

What it does:

- Logs in to the gateway with the tunnel key, which must be in OpenSSH format without a passphrase. Without OpenSSH's ssh-keygen on the device, `telepy-carrier keygen` makes it.
- Checks the gateway's host keys against the file the script wrote, which holds the keys Telepy announced through `GET /api/join/gateway`. A different key refuses the connection (exit 3), and nothing is registered.
- Asks for `tcpip-forward` 0, just like `ssh -R 0:…`: Telepy recognises the tunnel by its key and assigns its number itself. Every connection Telepy opens goes to this machine's SSH server (`--forward 0:<address>:<port>`, the LAN address when Dropbear only listens there).
- Reaches Telepy the same ways as the web-port helper: the SSH port, the web port (`--via-web`), or the SSH port first with the web port as a fallback (`--auto`). If `HTTPS_PROXY` was set during the install, it goes through that HTTP CONNECT proxy.
- Sends an SSH keepalive after 30 seconds without traffic and gives up after three unanswered ones. These timers are its own, not ssh's, so the ppoll bug behind [compat mode](#6-compat-mode) can't touch it: one probe, never compat mode.
- Exits with a non-zero code when the connection ends and lets the service manager start it again (procd `respawn`, systemd `Restart=always`, launchd `KeepAlive`, or the loop). SIGTERM ends it cleanly.

What it doesn't do: no shell, no agent or X11 forwarding, no `~/.ssh/config`, and only one forward. Keys with a passphrase are refused.

How you'll recognise it:

- On the device it's `~/.ssh/telepy-<id>-ws.bin`, run directly by the service, with no wrapper.
- The install record says `CLIENT=builtin (…)`. The join facts say `client: builtin (…)`, which the page shows as **Built-in client**.
- Telepy reads its command line the way it reads `ssh -R` when it surveys the device, renames the service, switches the way in or deletes the tunnel: the key from `--identity`, the forward from `--forward`, the server from `--server` (another server's port is never touched) and the known_hosts from `--known-hosts`.

## 1c. Windows

Windows 10 1809 or later and Windows Server 2019 or later get their own command. In **One command**, pick **Windows** as the place the tunnel runs, and paste the command into PowerShell or a Command Prompt on the PC:

```bat
powershell -NoProfile -ExecutionPolicy Bypass -Command "[Net.ServicePointManager]::SecurityProtocol=[Net.ServicePointManager]::SecurityProtocol -bor 3072; & ([scriptblock]::Create((irm -UseBasicParsing '<telepy>/api/join/install.ps1'))) -Token tpj_…"
```

It goes through the same steps as the Linux script, with Windows' own OpenSSH (`C:\Windows\System32\OpenSSH`), and only says Done once Telepy has logged in through the tunnel. Like the Linux script it reaches Telepy the automatic way by default: the prebuilt `telepy-carrier` for Windows (checksum checked, next to the launcher as `telepy-<id>-ws.exe`) tries the SSH port first and takes the web port when that is blocked. A command for the web port only uses only the web port; one for the SSH port only fetches no helper.

### Administrator or not

Like sudo on Linux, the window decides:

- A window opened with **Run as administrator**: the tunnel becomes a scheduled task (`\Telepy\telepy-<id>`) that starts at boot and runs as you, without storing your password.
- A normal window: the tunnel starts when you sign in (a value under your `HKCU\…\Run` key) and runs while you are signed in.

An administrator's keys are special on Windows: Windows' sshd reads the keys of every administrator from one file, `C:\ProgramData\ssh\administrators_authorized_keys`, which only an elevated window may change. So for an administrator's account in a normal window, the script asks Windows for permission (UAC) before it uses the command, and the join goes on in the elevated window. Saying no changes nothing, and the command stays unused.

### When OpenSSH Server is missing

Windows doesn't turn its OpenSSH Server on by default. As on Linux, the script says what is missing, why and the exact commands, and asks before it runs them:

- not installed: `Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0`, then the next two;
- installed but not running: `Set-Service -Name sshd -StartupType Automatic; Start-Service -Name sshd`.

They need an administrator, so a normal window shows Windows' permission prompt. With no terminal to ask on it stops; `-Yes` skips the question. Installing it adds a firewall rule that opens port 22 to your network. Telepy doesn't need that rule: `Disable-NetFirewallRule -Name OpenSSH-Server-In-TCP` turns it off.

### Testing first, what stays, removing it

- `-Check` in place of `-Token …` runs the checks without using the command. The page has it under **Test first without using the command**.
- On the PC: the key `~\.ssh\telepy_tunnel_ed25519`, the gateway's pinned keys in `~\.ssh\telepy_known_hosts`, the launcher `~\.ssh\telepy-<id>.ps1` (a loop around ssh.exe; `telepy-<id>.log` holds the last run's errors), and the task or the Run value. Telepy's service key is appended to the keys file sshd reads.
- Deleting the tunnel in Telepy with the device clean-up removes the task or the Run value, stops the launcher and its ssh, and removes the files. By hand: `powershell -NoProfile -ExecutionPolicy Bypass -File ~\.ssh\telepy-<id>.ps1 -Uninstall`. As on Linux, it then tells Telepy that the tunnel was removed here (the tunnel stays in Telepy, marked **Removed on device**) and asks about the two things that stay, the tunnel's key and Telepy's line in the keys file: `-Keys` removes both without asking, `-KeepKeys` keeps both, and neither goes while another launcher or a running ssh still uses the key. Administrators' keys live in a file only an elevated PowerShell may change; from a normal window it shows the line to remove instead.
- Running a new command on the same account rejoins the same tunnel, because the key is the same.

## 1d. Docker and Docker Compose

Pick **Docker / Compose**, then **Docker** or **Docker Compose**, when you'd rather have the tunnel in a container than as a service. It is the same script and the same one line, with nothing to prepare: it makes the key, registers the device, lets Telepy log in, starts the container and waits until Telepy has really logged in.

```sh
curl -fsSL '<telepy>/api/join/install.sh' | sh -s -- --token tpj_… --auto --service docker
```

Run it on the machine Docker runs on, as the account Telepy should log in to. There is no `sudo` in the command: the script uses it for the docker commands only, and only when your account can't use Docker itself. (Rejoining a tunnel that runs as a system service is the exception: only root can replace that one, so the command then has `sudo`.) You need Docker on Linux, or Docker Desktop or OrbStack on a Mac, and the machine's own SSH server. That last one is not a formality: the container carries the connection, but it is the machine you land on.

- **What runs** is a 4 MB BusyBox container with Telepy's own client in it. It has no privileges, can't write anything, and sees five files: the tunnel's settings, launcher, host keys, client and key. Docker restarts it when it stops and, once Docker itself is running again, after a reboot.
- **How it reaches Telepy** is automatic, as everywhere: the SSH port first, the web port when that is blocked.
- **With Compose** the container comes from `~/.ssh/telepy-docker-compose-<id>.yml`, which the script writes. The first lines of the file say how to stop, start and read it.

Before the token is used, the script tries from inside a container whether it can reach both Telepy and this machine's SSH server, and compares that server's host key with the one it checked from outside. If a firewall keeps containers away from port 22, or Docker lives on another machine, you hear about it while nothing has been changed yet.

Running the command again replaces the container, and you can move between Docker, Compose and a normal service that way. It is all or nothing: if the new container can't start, the one before it comes back, files included, and a run that was cut off half way is put right by the next one. That is also how a container gets a newer client: switching the way in, updating the helper and **Run it on the device for me** are not done from Telepy for a container. **Delete tunnel** removes the container and its files like any other install, or run `sh ~/.ssh/telepy-<id>.sh uninstall` on the device.

A few setups don't work, and the script says so before it registers anything: Docker with user namespaces (`userns-remap`), a Docker installed as a snap, which may not see hidden folders such as `~/.ssh`, SELinux rules that keep containers away from your home folder, and an SSH server with only an RSA host key. The command without Docker works on all of them.

On a Windows PC use the [Windows](#1c-windows) command.

## 2. What stays on the device

The service and its files are named after a random install id (`<id>` below), never after a user, a server or the tunnel's name. That way Telepy knows exactly what to clean up later.

In `~/.ssh`, or wherever `--ssh-dir` points:

- **The tunnel key**: `telepy_tunnel_ed25519` and its `.pub` (OpenSSH and the built-in client), or `telepy_tunnel_dropbear` and its `.pub` (dbclient).
- **`telepy-<id>.known_hosts`**: the gateway's pinned host keys. dbclient can't use a file like this and does it differently; see [When dbclient runs the tunnel](#when-dbclient-runs-the-tunnel).
- **`telepy-<id>.install`**, the settings file: every value the service reads (server, port, key, where the forward leads, keepalive, the web address), plus the record of the install (who installed it, the run-as and login accounts, shell, client, SSH server, authorized_keys path, service kind and files). It holds no token and no private key.
- **`telepy-<id>.sh`**, the launcher: the service runs it, and `sh telepy-<id>.sh uninstall` removes the install (see [One file holds the settings](./device-connections-names.md#one-file-holds-the-settings)).
- **The built-in client or the web-port helper**: `telepy-<id>-ws.bin` (or `telepy-<id>-ws.py` for python3). The launcher starts it; there is no wrapper of its own.

The service, depending on what the device has:

- **procd**: `/etc/init.d/telepy-<id>`. It restarts the tunnel 10 seconds after every exit and never gives up (`respawn 3600 10 0`), sends its output to `logread`, sets `HOME`, and names the run-as account when that isn't root. Next to it, `/lib/upgrade/keep.d/telepy-<id>` lists the files a [firmware upgrade](#4-openwrt-and-dropbear) has to keep.
- **systemd**: `telepy-<id>.service`, a system unit, or a `--user` unit without sudo.
- **launchd**: `com.telepy.tunnel.<id>`, a LaunchDaemon with sudo or a LaunchAgent without.
- **Neither**: a loop in `~/.ssh/telepy-<id>.sh` plus an `@reboot` crontab entry.

No log file is kept on the device. A device that can't reach Telepy tries again every 10 seconds, and one line per try with no end to it is how a router's storage fills up. So the loop and the launchd job throw away what ssh prints, while procd and systemd hand it to `logread` and the journal, which keep themselves within a limit. What happened to the tunnel (connects, disconnects, refused attempts) is on Telepy's Logs page.

- **To read ssh's own messages on a loop device**: run the ssh line from `~/.ssh/telepy-<id>.sh` by hand and watch what it prints. When a join's tunnel doesn't come up, the script does exactly that once and shows you the result.
- **On a Mac**: `launchctl print system/com.telepy.tunnel.<id>` (`gui/<uid>/…` for a LaunchAgent) shows the job's state and last exit code.
- **A device joined with an older script** still writes `~/.ssh/telepy-<id>.log` (`~/Library/Logs/telepy-<id>.log` on a Mac) until it gets a fresh service: run the rejoin command from the tunnel page on it (below), or switch or reinstall how it connects on the tunnel page's Device to Telepy tab, which replaces the service without dropping the tunnel.

And one line in the account's authorized_keys: Telepy's service key, appended once.

## 3. Running it again, and removing it

### Running it again

- **Same key, same tunnel**: Telepy identifies the device by its tunnel key, so running a new command on the same device reuses the tunnel. An install left under Telepy's earlier naming (`telepy-tunnel-<n>`) is cleaned up on the way.
- **A different service this time**: run it with sudo where the first run had none (or the other way round, or as a loop where there was a unit) and the device gets a service of another kind. Every service is named after the install id, so once the new one has started, any other service of that id on the device is the earlier run's: it is stopped and removed the way its own kind is, and two never compete for the tunnel. The new one starts first, so a failed start leaves the old one untouched. If this account may not remove the old one (a system service, no sudo), the script says so; run it again with sudo and it goes.
- **After a failed login**: fix the cause the page shows, create a new command and run it on the same device. It picks up the same tunnel.
- **Rejoining a tunnel you already have**: use **Rejoin this tunnel on its device** on the tunnel page's Device to Telepy tab (or `telepy rejoin <tunnel> --print`, or `POST /api/reverse/server/{id}/rejoin`) rather than Add device. Only the tunnel's owner can make this command, because it replaces the service on their device; someone the tunnel is shared with as ADMIN sees a note in its place. That command accepts this tunnel's key only: on another machine, or with another key, Telepy refuses it and nothing changes, no new tunnel and no changed key (a key this run had just created is deleted again). On the right machine it replaces the service in place: the same tunnel and install id, the files in the current layout, an old log removed. The page follows it as the old service handing over to the new one, in four steps; when a run is refused, the reason shows under the second step and the command still works.
- **With the CLI on the device itself**: `telepy join` runs this same script there after asking, with the token in a private file instead of on the command line; `telepy rejoin <tunnel> --here` does it for a tunnel you already have. `telepy join` only adds: when the account's key already is a tunnel, it is refused with nothing changed (`new_only` on `POST /api/reverse/join`). See [Add a device](cli-commands.md#add-a-device).
- **Telepy runs it for you**: **Run it on the device for me** next to the rejoin command on the tunnel page, `telepy rejoin <tunnel> --now`, or `POST /api/reverse/server/{id}/rejoin/run` has Telepy log in to the device through the tunnel and run the same rejoin there once, without anything to paste. It works on Linux and OpenWrt devices, and on Windows PCs whose tunnel starts with the computer, while the tunnel is online, and only for the tunnel's owner (a token needs `tunnels:join` and `ssh:exec`). Telepy logs in as the account the service needs: `root` for a system service (a system unit, an OpenWrt init script, root's loop), the account that runs it for a user service (systemd --user, a loop); that account must be one of the tunnel's login accounts, as there is no sudo path. The script runs detached from the connection it replaces, with the token in a file only that account can read, which the script deletes once read; Telepy follows it to the check, keeps the end of its output, and removes its folder. On a machine run by systemd it is handed to `systemd-run`, so it does not end with the SSH session: for an account other than root that needs lingering (`sudo loginctl enable-linger <account>`), and a tunnel kept by a reconnect loop there is not run this way. When the device's only HTTP tool is a wget without `--post-file`, nothing is installed, because the token would end up on its command line. It is tried once and **never again by itself**: when it fails, or Telepy cannot tell what happened, run `telepy rejoin <tunnel> --print` and paste that command on the device. On Windows, Telepy logs in as the administrator the tunnel runs as, and a one-time scheduled task that removes itself runs the script. When it cannot run at all (another system, no root login, not one service it recognises), nothing is sent and the answer says why.
- **Run it in a terminal on the device itself**, not in Telepy's web terminal: the service it replaces carries that connection.
- **Keep the level the service has.** With sudo the tunnel is a system service (a system unit, a LaunchDaemon, an init script); without, a user service (systemd --user, a LaunchAgent, a loop). The tunnel page offers the sudo command only when the last survey found a system service. Without sudo, a system service already running a tunnel with the same key to this server cannot be replaced: the script says so and stops before it touches anything, so no user-level copy ends up fighting it. With sudo, a user-level copy of the tunnel is removed, so exactly one service is left. To move a system service down to the user level, remove it first with `sh ~/.ssh/telepy-<id>.sh uninstall`, run as the tunnel's account (it asks for sudo itself for the system file), then rejoin without sudo. The tunnel page's command for a system service puts the sudo one first; an OpenWrt router gets its own line (wget, no sudo); on another machine where you are root already, run the one without sudo.

### When the download or the answer got lost

- **A damaged download**: Telepy appends `# telepy-sha256: <hex>` to the script. Run from a file, the script checks it and says the download is damaged if anything is missing.
- **A broken first line**: a truncated start (once, line 2 arrived as `in this machine as a device…`), Windows line endings or a byte-order mark make sh fail on the first line, before the script can say anything. That's why **Download, check, run** runs `sh -n` first. `curl | sh` can't check itself, so it blocks nothing.
- **A lost registration answer**: the script never sends the registration twice. It asks `POST /api/join/status`; if the device is already registered or further, it fetches the same settings again with `POST /api/join/config` (same ticket, same tunnel). Otherwise it asks you to run the command again, since the ticket is still waiting.
- **The token stays out of URLs**: the script sends it in the body of a `POST` (`/api/join/register`, `/api/join/status`, `/api/join/config`), so no proxy, access log or debug log in between keeps it. The older `/api/join/<token>` addresses still answer. That body goes to curl through its standard input (written by the shell's own `printf`), and to wget or uclient-fetch through a file in the script's private folder when they support `--post-file`, so it is not on a command line either; only an older wget without `--post-file` still gets it there.
- **A restart of Telepy keeps the command**: join commands are stored in Telepy's database, so a command being pasted or a join waiting for its check goes on after an update. A rejoin that was waiting for its new service when Telepy restarted is checked through whichever connection the tunnel has then, which may still be the earlier service; the command's details say so.
- **An existing tunnel changes only after the check**: registering a key Telepy already knows reuses that tunnel. Its login account, way in and what the script found are written once Telepy has logged in through the tunnel, because that login is what shows the machine holds the private key. A public key alone is not enough. A new tunnel takes them at registration. When another command registers the same tunnel, earlier commands that haven't been checked yet end there, so they can't apply older settings later.

`--check` never uses the token, so you can repeat it as often as you like.

### Removing it

**On the device**, run `sh ~/.ssh/telepy-<id>.sh uninstall` as the account the tunnel runs as (the install prints the exact line at the end; it asks for sudo itself when the service is a system one). It stops and removes the service and the files the install made. For dbclient, it removes only the known_hosts lines the install added, and leaves those another tunnel here still needs.

Two things outlive the install, and at a terminal it asks about each (the default is to keep):

- **Telepy's login key** in authorized_keys. While that line is there, this Telepy server can still log in to the account. The install recorded the line it wrote, so exactly that one goes and every other line stays as it was.
- **The tunnel's own key.** Keep it, and running the join again brings back the same tunnel. Delete it, and a join makes a new one.

`uninstall --keys` removes both without asking, and `uninstall --keep-keys` keeps both. In a script, with no terminal to ask in, both stay unless you pass `--keys`. Neither is touched while something else still needs it: a second install that shares the key, a script or crontab line that names it, a program running with it. A key Telepy did not make (your own `id_ed25519` in an older install) is never offered. An install from before Telepy recorded the line keeps it and says so, as there is no telling which line it was.

**Telepy is told.** Once the service is stopped, the uninstall logs in one last time with the tunnel's key and says that the tunnel was removed here. Telepy does not delete anything on that word: the tunnel stays in the list, marked **Removed on device** instead of plain offline, its owner and ADMIN sharees get a notification, and deleting it is still the owner's call. If the device connects again (you ran the join once more), the mark goes by itself. When Telepy can't be reached at that moment, or is an older version, the uninstall says so and the tunnel simply shows as offline.

**From Telepy**, delete the tunnel. While the device is online, **Remove the tunnel service from the device** (on by default) finds this install and removes it, including procd init scripts (disabled first, then stopped and deleted), the install record and dbclient's known_hosts lines. The device survey lists those parts as `initd`, `record` and `known_hosts`.

## 4. OpenWrt and Dropbear

Stock OpenWrt is the hardest case and the one that shaped the script most: BusyBox ash, no curl, Dropbear as both SSH server and client, procd, and a `/tmp` that is gone after a reboot. Pick **OpenWrt** on the create page, log in to the router as root (`ssh root@192.168.1.1`, or whatever its address is) and paste:

```sh
wget -O- '<telepy>/api/join/install.sh' | sh -s -- --token tpj_… --auto
```

**Step by step** has nothing for routers: its scripts want bash, curl and systemd. Its first step and its connect step say so and have a button that switches to the one command. In the connect step the tunnel already exists, and the one command makes a key of its own, so the button asks first, then deletes that unused tunnel and starts over with the same name. If you already ran the authorize step on the device, the key line it added stays there; it no longer opens anything, and you can remove it.

What the script does about each oddity:

- **No curl, no sudo**: the command uses `wget`, which on OpenWrt is uclient-fetch, and you are root already. The script copes with uclient-fetch too.
- **https on OpenWrt 19.07**: its `wget` can't open https until you run `opkg update && opkg install ca-bundle libustream-openssl`. 21.02 and later can.
- **The SSH client**: on stock OpenWrt, `ssh` is Dropbear wearing an OpenSSH name tag. On x86-64 and ARM routers the built-in client runs the tunnel, so no extra package is needed, and one that is there is left alone. On MIPS routers, which have no built-in client, dbclient runs it, as long as its `dropbearkey` can make an ed25519 key; when the OpenSSH client is installed (`opkg install openssh-client openssh-keygen`; `apk add openssh-client openssh-keygen` on 25.12), the script uses that instead.
- **`ssh-keygen` on OpenWrt 25.12**: there it is Dropbear too, and it writes a key the built-in client can't read. The script checks whose it is and makes the key with a tool that fits. A key an earlier attempt left in that format is moved to `telepy_tunnel_dropbear` (converted when `dropbearconvert` is there), and otherwise a new one is made. To keep the tunnel that key belongs to, run the command with `--client dbclient`.
- **The SSH server**: the host keys are read as root with `dropbearkey -y`. A Dropbear that only listens on the LAN address is reached on that address.
- **Telepy's key**: root's keys live in `/etc/dropbear/authorized_keys`, and that's where the service key goes.
- **The service**: a procd init script, `/etc/init.d/telepy-<id>`, that restarts the tunnel 10 seconds after every exit. Its logs are in `logread`.
- **Firmware upgrades**: `sysupgrade` writes a new system and brings back only the files it has been told about, so a tunnel used to vanish with the old firmware. Now the join lists its files (the key, the settings, the service, root's `authorized_keys`) in `/lib/upgrade/keep.d/telepy-<id>`, and after an upgrade that keeps the settings the router is back in Telepy by itself. Two things to know: with "Keep settings" off (`sysupgrade -n`), everything goes, as you asked; and packages never come back by themselves. That's why an OpenSSH client that is only a package doesn't get to run the tunnel when the built-in client can: that one is a file of the tunnel, and it's on the list. The key stays the same, so it's still the same tunnel. OpenSSH keeps the job with `--client openssh` (say it again when you rejoin), on a CPU without a built-in client, or when you added a jump host or extra arguments to its settings; the join then reminds you to install the package again after an upgrade. A tunnel that already runs on such a package: [rejoin](#3-running-it-again-and-removing-it) it once. A router without that file joined with an older Telepy: [rejoin](#3-running-it-again-and-removing-it) it once before its next upgrade.
- **Storage**: the script warns when `--ssh-dir` sits on tmpfs.

### Dropbear's client and Telepy's gateway

Dropbear's client sends a guessed first packet during the key exchange (the default; a build can turn it off). Builds that guess and also negotiate strict key exchange (stock OpenWrt 23.05's Dropbear 2022.82 has it backported) used to be dropped by Telepy's gateway, which miscounted that packet, so a router with only dbclient and no built-in client (in practice, MIPS) couldn't bring a tunnel up.

It was a bug in russh, the SSH library behind the gateway. The fix of about 20 lines went upstream as [Eugeny/russh PR #805](https://github.com/Eugeny/russh/pull/805) (issue [#804](https://github.com/Eugeny/russh/issues/804)) and shipped in russh 0.65.1. Telepy's gateway uses russh 0.66 since December 2026, and dbclient works with no change to the script.

Measured on 2026-12-21: stock OpenWrt 23.05.5's dbclient was dropped by a gateway on russh 0.64.1 and joined through to verified on 0.66.2. The GL-AR750S's own build of Dropbear 2022.82 has no strict key exchange and got through either way.

Against an older Telepy server the script's gateway check still catches it before the token is used and stops with `the gateway closed the connection during the key exchange`, suggesting to update Telepy or install the OpenSSH client and re-run with `--client openssh`.

<details>
<summary>The details of the strict key exchange bug</summary>

OpenWrt 23.05 backported the Terrapin fix (`kex-strict-c-v00@openssh.com`) to Dropbear 2022.82. Dropbear's key exchange list starts with `kexguess2@matt.ucc.asn.au`, and with the default build options it sends a `first_kex_packet_follows` guess.

After ignoring a wrong guess, russh 0.64.1 sees the real `KEX_ECDH_INIT` at sequence number 2, treats it as a strict key exchange violation (`strict kex violated at sequence no. 2, message type: 30`) and disconnects. Any Dropbear build that guesses (the default; `DROPBEAR_KEX_FIRST_FOLLOWS` turns it off) and negotiates strict key exchange was affected, the newer 2024.86 included. OpenSSH clients never guess, which is why this never came up before.

RFC 4253 §7.1 allows guessing, and OpenSSH servers have always accepted Dropbear. The fix shifts the sequence check by one after an ignored guess. A gateway with that fix was tested with dbclient 2022.82 on stock OpenWrt in Docker: connected, then verified.

</details>

### When dbclient runs the tunnel

These details matter when dbclient runs the tunnel, because nothing better is there or because you asked for it with `--client dbclient`:

- **Version**: dbclient needs `ExitOnForwardFailure` (Dropbear 2016.73 or newer) and the `-K` and `-R` options.
- **Keepalive**: dbclient uses its own `-K 30`, which disconnects after three unanswered probes. It isn't affected by the ppoll bug and never gets compat mode.
- **Its own key format**: dbclient 2022.82 can't read an OpenSSH-format private key (`Exited: String too long`, measured), so the two clients keep separate key files. With `dropbearconvert` the key is converted and the device keeps its tunnel; without it, a new key means a new device in Telepy's eyes, and the script says so. Stock OpenWrt has no `dropbearconvert`.
- **known_hosts**: dbclient has no `UserKnownHostsFile` or `HostKeyAlias`, so the gateway's host key goes into the run-as account's `~/.ssh/known_hosts` as `<gateway host> <type> <key>`. No comment is allowed after the key: dbclient decodes the rest of the line as the key, and a comment makes it mismatch (measured).
- **Only those lines**: the lines added are listed in the install record as `KNOWN_HOSTS_LINE=`, and both the uninstall script and tunnel deletion remove only those. A line that another tunnel on this device still needs stays until that tunnel is removed too.
- **Ed25519**: the script makes the tunnel key with `dropbearkey -t ed25519`. A Dropbear built without ed25519 (an option some small-flash images turn off) can't, and the script stops at the key step, before the token is used.
- **Name clashes**: dbclient compares host names, not ports. If the same host name already has a different key of the same type, the script stops and explains.
- **A fixed path**: the service names `/usr/bin/dbclient` itself. On stock OpenWrt `ssh` points to dropbear, but a later `opkg install openssh-client` replaces it with OpenSSH; a service calling `ssh` would then run OpenSSH with dbclient's arguments (`-K 30 -I 0` read as other options, ending in a connection to `0.0.0.30`).
- **The web port**: dbclient goes through the same helper wrapper with `-J`.

## 5. Networks that block the SSH port

Some networks only let the web port out, and some web names sit behind a proxy that only carries web traffic. The tunnel can ride inside a WebSocket on Telepy's web port instead. The SSH session inside, its keys and its host-key check stay the same.

- **Automatic** (`--auto`, the default everywhere, and the only way the web offers): the SSH port first, the web port whenever that is blocked, decided again on every connection.
- **One port only** (`--via-ssh` / `--via-web`, for the script run by hand): always that port. Devices installed before every device became automatic may still be set up this way; the tunnel page's **Device to Telepy** tab offers **Switch to automatic** for them.

Either way the device needs a small helper:

- **The prebuilt `telepy-carrier`** for the device's CPU, downloaded from Telepy and checked against its sha256. With the built-in client, the client is its own helper.
- **python3**, when there is no prebuilt helper for that CPU.
- **Neither**: with Automatic the tunnel simply uses the SSH port and the script says so; with Web port only, it's an error.

`--carrier auto|binary|python` picks the helper yourself.

If the device needs an HTTP proxy to get out, set `HTTPS_PROXY` (or `https_proxy`) when you run the command. Services have no environment of their own, so the script writes the proxy into the service's command.

On the web port the helper introduces itself with an ordinary desktop Chrome User-Agent, so a proxy or firewall that only reads that header waves it through like any other visit. If yours only lets one particular string out, an admin enters it in **Site settings → Devices & network** (Device carrier user agent); devices that join or switch how they connect afterwards carry it. Only the User-Agent changes, though: the TLS handshake is still the helper's own, and services that fingerprint it, such as Cloudflare's bot detection, can tell it is not Chrome. There, a rule that lets `/ws/gateway/` through is the fix, not a better costume.

The gateway check before registration tells you when this is needed: if both test handshakes time out or can't connect, outbound TCP to the gateway's port is blocked. Allow it, or use `--auto` or `--via-web`. How the web port works on Telepy's side is described in [Device connections](device-connections-gateway.md#the-web-port-websocket).

## 6. Compat mode

Before registering (which uses up the token), the script asks Telepy for the gateway's address, port, account and host keys through the public `GET /api/join/gateway`, pins the keys, and connects twice:

1. with `-o ServerAliveInterval=30 -o ServerAliveCountMax=3`;
2. without.

Same gateway, same options; only ServerAlive differs. Neither connection sends a key (`PubkeyAuthentication=no`): a full key exchange that ends in `Permission denied` counts as success, and the gateway records no event for it.

| First | Second | What the script does |
|---|---|---|
| ok | — | Normal SSH keepalives (`keepalive=ssh`), as before |
| timeout | ok | Hands the tunnel to a client with its own keepalive when one can take it, else switches to compat mode |
| timeout or unreachable | timeout or unreachable | Stops: outbound TCP to the gateway is blocked. Use `--auto` or `--via-web`. Compat mode is not applied |
| host key mismatch | — | Stops: the gateway's host key isn't the one Telepy announced |

The second row is a real bug, OpenWrt #12574. On some builds, fortify-headers' `ppoll` reads a 64-bit `time_t` as 32-bit, so on big-endian ath79 routers such as the GL-AR750S, 30 seconds becomes 30 nanoseconds. That's not long enough to wait for anything, let alone a key exchange: ssh times out the moment any timeout is set.

So the script first looks for a client whose keepalive is its own timer and never meets the bug: the built-in client when Telepy has one for the CPU, else dbclient. It has to pass the same gateway check and keep the device the same device:

- dbclient can't read an OpenSSH-format key. A device that already has one keeps it only through `dropbearconvert` (`opkg install dropbearconvert`); without it the script stays on compat mode and names the package, rather than make a new key that Telepy would see as a new device.
- dbclient pins the gateway in the account's own `~/.ssh/known_hosts`. Another key for the same name there also leaves it on compat mode.
- The built-in client takes the device's ed25519 key in OpenSSH format. A device already known by a Dropbear-format key goes to dbclient as it is.
- Two key files holding two different keys, or a key that can't be read, leave OpenSSH in compat mode: which key Telepy knows the device by isn't clear.
- It happens only when `--client` wasn't given. `--client openssh` keeps OpenSSH, in compat mode.

Measured on stock OpenWrt 23.05.5 with the OpenSSH client and a stand-in for the bug: dbclient noticed a link that had silently stopped passing packets after 93 seconds, and was back 21 seconds after the link was.

Compat mode turns SSH keepalives off: `ServerAliveInterval=0 -o TCPKeepAlive=yes`. The join facts record it as `facts.compat = ["no_server_alive"]`, and the page and the tunnel's events show it (**Compat mode: SSH keepalives are off on this device**).

- `--no-compat` forbids the automatic switch to compat mode: when no other client can take over, the script stops and explains instead.
- `--compat-no-server-alive` forces compat mode.

What it costs, printed on the device and kept in the facts and the install record:

- **No SSH heartbeat**: a dead link is only noticed by TCP keepalive, and the kernel default is often two hours.
- **A running process proves little**: procd and systemd restart ssh only after it exits, so a live process doesn't mean a working tunnel.
- **A workaround, not a fix**: the underlying package bug is still there.

dbclient (with its own `-K 30`) and the built-in client (one probe, its own timers) never need compat mode.

## 7. What works after joining

Most of Telepy works the same on small Dropbear / BusyBox devices:

| Feature | On Dropbear / BusyBox devices |
|---|---|
| Terminal | Works (a PTY shell; ash) |
| File manager / SFTP | Without an sftp-server (on OpenWrt: `opkg install openssh-sftp-server`), the file manager falls back to exec. The SFTP REST API needs sftp |
| Device key lists (installing people's keys when you share) | Without the sftp subsystem, keys are written over exec (`cat`, then a temporary file and `mv -f`). Root on OpenWrt with Dropbear gets `/etc/dropbear/authorized_keys`, the same file the join uses |
| Device facts, LAN scan | The scripts are POSIX / BusyBox-compatible. `ifconfig` stands in when `ip` has no `-o`; without `getent`, names aren't resolved |
| Renaming the service, switching the way in | Work with procd (`/etc/init.d/telepy-<id>`, the same shape the join installs). Surveying and deleting work too |
| Remote desktop / browser | Go through the device sshd's direct-tcpip, which Dropbear allows by default |
| Native Windows | One command (PowerShell; automatic, the web port or the SSH port) or Step by step |

One Dropbear limit Telepy works around for you: it refuses exec commands over 9000 bytes.

Telepy's survey and delete scripts are about 25 KB, so long scripts are written to a temporary file on the device in pieces of up to 6000 characters (with `umask 077`), then run with `sh` and deleted. Short scripts still go as one `sh -c`. Writing key lists over exec is split the same way.

Before this, Dropbear simply closed the channel and Telepy reported `the script stopped early (exit None)`.

## 8. When it fails

The script stops with a message that says what to do next. It would rather stop and explain than leave you a half-installed service and a mystery. Here are the usual ones, quoted the way the script prints them, by when they happen.

### Before the token is used

Nothing has been registered yet, so fix the cause and run the same command again.

- `nothing was installed: there is no terminal here to ask on` or `nothing was installed (you answered no)`: the SSH server is missing ([When the SSH server is missing](#when-the-ssh-server-is-missing)). Run the commands it printed yourself, or run the join command again on a terminal, or with `--yes` (`-Yes` on Windows).
- Windows: `the permission prompt was declined` or `Windows cannot ask for permission in this session`: run the command in PowerShell opened with **Run as administrator** ([Administrator or not](#administrator-or-not)).
- `cannot reach <Telepy address>`: the device can't reach Telepy's web address. With wget or uclient-fetch, https also needs CA certificates (the message names the package for this machine), and a wrong clock breaks TLS too.
- `no SSH server answers on <address>:<port>`: nothing listens there. Start an SSH server (the message gives this machine's install command), or point the script at the right one with `--ssh-port` / `--ssh-host`. On a Mac, turn on Remote Login under System Settings > General > Sharing.
- `this machine's SSH server refuses new connections for a moment`: OpenSSH 9.8 and later stops answering an address after many connections in a row that end without a login. The script waits for it and goes on by itself. When it says `still refuses` after 90 seconds, something else on this machine keeps connecting to the SSH server; stop that, or run the command again later. Nothing was registered.
- `the SSH server on … answers, but its host key could not be read`: run as root, or install openssh-client (for ssh-keyscan). Typical on OpenWrt without root.
- `none of the host keys found … matched the server`: another SSH server may be listening there. Pass `--ssh-port` / `--ssh-host` for the right one.
- `no SSH client: no OpenSSH, no built-in client … and no dbclient`: install the OpenSSH client (the message shows how), or ask your Telepy admin to make `telepy-carrier` available (`telepy-server fetch-carriers`).
- `cannot connect to <gateway>` or `cannot complete an SSH handshake with <gateway>`: outbound TCP to the gateway's port is blocked. Allow it, or use `--auto` / `--via-web` ([Networks that block the SSH port](#5-networks-that-block-the-ssh-port)).
- `the gateway's host key does not match what Telepy announced`: whatever answered on the gateway's address isn't the gateway Telepy described, so the script stops.
- `the handshake times out as soon as ServerAliveInterval is set`: you ran with `--no-compat` on a build with the ppoll bug. Re-run without it, or with `--compat-no-server-alive` ([Compat mode](#6-compat-mode)).
- `the gateway closed the connection during the key exchange`: most likely the Telepy server is older than the fix that lets Dropbear's client in. Update Telepy, or install the OpenSSH client and re-run with `--client openssh` ([Dropbear's client and Telepy's gateway](#dropbears-client-and-telepys-gateway)).
- `… has Windows line endings (CRLF)`, `… starts with a UTF-8 byte-order mark` or `… is damaged or incomplete (checksum mismatch)`: download the script again with `curl -o` or `wget -O` instead of saving it through an editor.
- `<known_hosts file> already has a different … key for <gateway host>` (dbclient only): remove that line if it is stale, or install OpenSSH and re-run with `--client openssh`.

### At registration

- `This join command is invalid or has expired.` or `This join command was already used.`: commands work once and expire after 30 minutes. Create a new one in Telepy.
- `This machine is already managed by another Telepy account`: its SSH host key is pinned by another account's tunnel. Ask that account to share the device with you. If this machine is a clone, regenerate its host keys (`ssh-keygen -A`) and try again.
- `this machine is already your tunnel '<name>'`: only a warning. Two tunnels to one machine work, but they manage accounts and keys separately; adding this account to the existing tunnel is usually tidier.

### After registration

- `the tunnel did not come up within 120 seconds`: the service keeps retrying every 10 seconds, and Telepy shows the device once it connects. With a loop or launchd the script runs the tunnel's command once more itself and prints what it said; otherwise check the logs from the `Logs:` line it printed (`logread -e telepy-<id>` or `journalctl -u telepy-<id> -f`). Make sure outbound TCP to the gateway's port is allowed.
- `login verified` says `NO: …` (the page: the tunnel is up, but the test login failed): fix the cause shown, then run a new command on the same device. It reuses the same tunnel.
- `the tunnel is up, but Telepy has not finished checking the login`: open the device in Telepy from the link the script printed.
- `the tunnel stops when <user> logs out`: a user service without sudo. Run `sudo loginctl enable-linger <user>`, or re-run with sudo. On a Mac without sudo, the LaunchAgent likewise only runs while you are logged in.
- `started in the background, but it will NOT come back after a reboot`: there is no service manager and crontab failed. Start it again after a reboot, or fix crontab and re-run.
- `<dir> is on tmpfs: everything written there is lost at reboot`: pass `--ssh-dir` with a directory that survives a reboot.

## 9. Known limits

- **Windows**: local accounts only for now; a domain or Entra account stops with a message (use Step by step). A join run over SSH in a normal window keeps the tunnel only until that SSH login ends; it starts again when you sign in on the PC. The boot task has been tested starting and carrying the tunnel, not yet across a real reboot. The device install view lists what runs the tunnel on Windows too; it never renames or tidies it there, and switches the way in only for a task that starts at boot (not for an install that starts at sign-in). The helper on the device (`telepy-<id>-ws.exe`) is updated as on the other systems.
- **dbclient's known_hosts**: it compares host names only, so one host name can't hold two keys of the same type, and there is no `UserKnownHostsFile` or `HostKeyAlias`. Without `dropbearconvert` (stock OpenWrt has none), keys can't be converted when you switch clients.
- **Compat mode**: a workaround, not a fix. The SSH heartbeat is off and drops are noticed slowly.
- **OpenWrt without root**: when `/etc/dropbear/*_host_key` isn't readable and there is no `/etc/ssh/*.pub` and no ssh-keyscan, the host key has no source. The script stops and explains.
- **`/etc/rc.local`**: a hand-written tunnel line there isn't renamed or switched automatically.
- **No helper for the web port**: ARM routers (aarch64, armv7, armv6) get the prebuilt `telepy-carrier`. A router with another CPU (MIPS) and no python3 has no helper, so switching it to **Automatic** (the tunnel page's **Device to Telepy** tab) installs a new service that uses only the SSH port, and says so (`no_carrier`).
- **Several addresses**: the script uses the SSH server's bind address as the tunnel's target. If the server is bound to several non-loopback addresses, it takes the first.

## 10. Where it has been tested

On real platforms, as of 2026-10-30 (the built-in client on 2026-11-01):

- **Stock OpenWrt 23.05.5** (x86-64, in Docker): joined and verified with the built-in client and no extra package, and again with the OpenSSH client installed. procd brought the tunnel back after a container restart.
- **GL.iNet GL-AR750S** (OpenWrt 22.03.4, MIPS, OpenSSH client, Dropbear server): `--check` passed, the ppoll bug was reproduced on real hardware, and a full join in compat mode reached verified, then uninstalled cleanly.
- **GL.iNet GL-MT3000** (aarch64, OpenSSH client, Dropbear 2024.86): `--check` passed with normal keepalives. Preflight only, no join.
- **Alpine 3.20** (ash, Dropbear server, OpenSSH client, no procd): joined as a background loop with a crond `@reboot` entry and verified; the uninstall removed the process and the crontab line.
- **Windows Server 2025** (GitHub's windows-2025 runner, Windows PowerShell 5.1, OpenSSH for Windows 9.5), 2026-12-21: a standard account joined over SSH (a Run value; another startup item next to it kept). With OpenSSH Server stopped and disabled, an administrator's join stopped with no terminal, stopped on `n`, and on `y` started the server and joined as a boot task with `administrators_authorized_keys`; the command stayed unused after the first two. Deleting the tunnel removed the task, the launcher, its ssh and its `telepy-carrier`. A join for the web port only connected through `telepy-carrier` without touching the SSH port.
- **Debian 13 without an SSH server** (in Docker), 2026-12-21: the served script stopped with no terminal and on `n`, installing nothing and leaving the command unused; on `y` it installed and started OpenSSH and the join was verified.
- **Stock OpenWrt 23.05.5 with only dbclient** (in Docker), 2026-12-21: a join with `--client dbclient` reached verified against a gateway on russh 0.66.2, the SSH port first and the web-port helper as the second way; a gateway on russh 0.64.1 dropped the same dbclient during the key exchange.
- **The one-line OpenWrt command on stock 23.05.5 and 25.12.0** (x86-64, in Docker), 2026-12-22: pasted as it is, without installing anything first, both joined and were verified. On 25.12.0 a second run also repaired the join that Dropbear's `ssh-keygen` had broken.
- **A real firmware upgrade** (whole stock x86-64 routers in an emulator), 2026-12-22: 23.05.5 to 24.10.4 to 25.12.7 on one, 24.10.4 to 25.12.7 on another, with `sysupgrade` and the settings kept. Each time the tunnel was back within about a minute, with nothing done by hand.
- **A firmware upgrade with the OpenSSH client from a package** (the same emulated routers, 23.05.5 to 24.10.4), 2026-12-23: a tunnel that ran on the package's ssh stayed down afterwards; after one rejoin, which moved it to the built-in client with the same key, it was back in about a minute.

Telepy's automated tests also run the served script with a real `/bin/sh` against a real gateway on every CI run.

<details>
<summary>Full test notes and the Docker recipe</summary>

**Automated (every CI run)**

- The backend's unit tests cover the facts allow-list, the soft responses, the checksum and the exec write commands.
- API tests cover the soft responses, `/api/join/gateway`, recovery through `/config`, form content types, and the facts reaching the ticket, the events and the device's install view.
- The script test runs the script the server sends (checksum included) with a real `/bin/sh` against the test lab's real gateway and a real HTTP listener, with a lab machine as the device's sshd.
- That test covers broken files and CRLF, `--check` using no token and writing nothing, the message for a wrong port, a real join through to verified, the record's contents, and the tunnel dropping after the uninstall. It passes on macOS `/bin/sh` with OpenSSH 10.3.

**Stock OpenWrt 23.05.5 rootfs** (x86-64 emulated under OrbStack; ash, BusyBox 1.36, Dropbear 2022.82 server and dbclient, uclient-fetch, procd started as `/sbin/init`, `--privileged`):

- `--check` passed: both host keys came from `dropbearkey -y` and were verified with strict handshakes, and the gateway's two host keys were pinned.
- A real join went connected → verified (root, through `/etc/dropbear/authorized_keys`), using the patched gateway for dbclient. After a container restart procd brought the tunnel back by itself.
- After a server restart, dbclient noticed the drop within about a minute with `-K 30`, and procd reconnected 10 seconds later.
- The device key list went through the exec fallback (`installed`, `verified`), and the panel showed `/etc/dropbear/authorized_keys`.
- The survey found the procd service, the process, the key and the record. After the uninstall the init.d and rc.d entries and the process were gone, the key stayed, and the gateway released the forward.

**The same rootfs with `opkg install openssh-client openssh-keygen`** (Dropbear server, OpenSSH 9.8 client, no ssh-keyscan): `--check` passed, the host keys again came from `dropbearkey -y`, and keepalive used OpenSSH's ServerAlive.

**Built-in client (2026-11-01)**: the stock rootfs without `openssh-client` (no ssh, ssh-keygen or ssh-keyscan; only dbclient), with a `telepy-carrier` for `x86_64-unknown-linux-musl` placed in `CARRIER_DIR` and served as is by `/api/join/carrier/<target>`.

- `--check` picked the built-in client: the ed25519 host key from `dropbearkey -y` was verified with `tunnel --probe`, the gateway probe worked over the SSH port, and no compat mode.
- A real join made the key with `telepy-carrier keygen` and reached connected → verified as the procd service `telepy-<id>` running `telepy-<id>-ws.bin tunnel …` (about 7 MB RSS). procd brought it back after a container restart.
- Switching it to automatic moved it, make-before-break, to a fresh install id with both `--server` and `--ws`.
- Deleting the tunnel together with the service and the service key left no Telepy file in `/etc/init.d` or `/root/.ssh`, and no process.

**Alpine 3.20** (ash, Dropbear 2024.85 server, OpenSSH 9.7 client, no procd): `--check` passed with both the keyscan and the dropbearkey sources verified; a real join as a background loop with crond's `@reboot` reached verified; the uninstall removed the process and the crontab line.

**Real devices (2026-10-30, run through `telepy exec` from the production server, with a development server on the same LAN)**:

- **GL-AR750S** (OpenWrt 22.03.4, mips, BusyBox 1.35, OpenSSH 8.9p1 client, Dropbear 2022.82 server, curl):
  - `--check` passed. The two host keys from `dropbearkey -y` were right, and the two in `/etc/ssh/*.pub` were correctly judged "not the server listening now" and ignored.
  - The gateway probe timed out with ServerAlive and worked without it, so the script switched to compat mode by itself.
  - A real join installed the procd service `telepy-caqgap9k` and reached connected → verified (root, compat).
  - After the uninstall only production's own `telepy-47xzwr2e` remained, still running. The development server's forward was released, and the key and the authorized_keys line stayed by design (the development one was removed by hand).
  - Nothing in Dropbear or the network settings was touched.
- **GL-MT3000** (GL 21.02-SNAPSHOT, aarch64, BusyBox 1.33, OpenSSH 8.4p1, Dropbear 2024.86): `--check` passed, keepalive stayed on SSH (the ServerAlive handshake worked), and the host keys came from `dropbearkey -y`, ecdsa included. Preflight only.
- On both, BusyBox `nc` has no `-w` (it prints its usage), so the banner came from `ssh -v`. The script now retries `nc` under its watchdog when `-w` fails.

**Docker recipe**, with a Telepy server running natively on the host (API on 18872, gateway on 24872, `SERVER_DOMAIN=host.docker.internal`):

```sh
docker run -d --platform linux/amd64 --privileged --cgroupns=host --name telepy-wrt openwrt/rootfs:x86-64-23.05.5 /sbin/init
docker exec telepy-wrt sh -c 'wget -O /root/j.sh http://host.docker.internal:18872/api/join/install.sh && sh /root/j.sh --check'
docker exec telepy-wrt sh /root/j.sh --token tpj_…        # stock: the built-in client (with a telepy-carrier in CARRIER_DIR) + procd
docker exec telepy-wrt sh -c 'opkg update && opkg install openssh-client openssh-keygen' && docker exec telepy-wrt sh /root/j.sh --check
```

</details>
