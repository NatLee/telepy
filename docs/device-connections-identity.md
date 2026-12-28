# Keys, machine identity and shared connections

<p align="center"><b>English</b> | <a href="./device-connections-identity.zh-TW.md">繁體中文</a> | <a href="./device-connections-identity.ja.md">日本語</a></p>

Part of [How the backend reaches devices](./device-connections.md). This page covers how the gateway recognises a tunnel by its key, how the backend makes sure it is talking to the right machine, and how it shares one connection per device and account. How a device reaches the gateway in the first place is in [The way in: from device to gateway](./device-connections-gateway.md).

## The tunnel is identified by its key

The gateway already knows which tunnel is connecting when the key logs in. So when the device asks to forward a port, the number it asks for doesn't matter:

- Asking for 0, or for someone else's number, makes no difference. The forward is recorded under the tunnel's own number (`reverse_port`), and that is the number returned to the device.
- When the requested number differs, the `forward` event notes it.
- A user key can't identify a tunnel, so as before it may only forward the numbers of tunnels its owner owns.

Device scripts always write `-R 0` (`SSH_TUNNEL_PORT=0` in the Docker flavours, and in the one-command join too). The number exists only on the server.

The removal script that runs when you delete a tunnel finds the tunnel's things the same way, by **key**: `-i <key file>` or `IdentityFile` in a command line or file, Docker's `KEY_FILE=` or `<path>:/id_rsa`, or a key a container mounts at `/id_rsa`. The `.pub` next to it, or `ssh-keygen -y`, has to produce the tunnel key. Older scripts that carry a port number are still recognised by the number.

When the one-command join's background loop is re-run, it finds the old ssh by this tunnel's own known_hosts file (`telepy-<install id>.known_hosts`). The number can't identify it, and the key file may also serve a tunnel on another Telepy server (see [Leaving other servers alone](./device-connections-names.md#leaving-other-servers-alone)).

### Laptops connect by tunnel name

A laptop's `direct-tcpip` accepts `<tunnel name>:<any port>` as well as `localhost:<number>`; names are unique across the site. So the device block in the generated ssh config is simply `HostName <name>` / `Port 22`, reached through `ProxyCommand ssh -W %h:%p <server block>`. Older config files keep working.

Names are matched ignoring case, because OpenSSH lowercases `HostName` before putting it in `%h` (`MyBox` reaches the gateway as `mybox`). An exact match wins; otherwise the gateway picks the one this key may reach. Matching used to be exact, so a tunnel with capitals in its name was refused (`administratively prohibited`).

Who may connect hasn't changed: the owner, an ADMIN, or a sharee with at least one allowed account, and a sensitive tunnel needs a confirmation in the web UI first. The gateway refuses a personal key at login when:

- it has expired (logged as an `expired_key` event);
- the account is disabled;
- an admin has turned off the "Personal SSH keys" feature for that person.

A connection that is already signed in doesn't outlive its key either. When a personal key is deleted in Telepy, replaced by another, or its time runs out, the SSH sessions it signed in through the gateway are cut (an expired one within 10 seconds): the person is told why, and the tunnel's log gets a `session_ended` line. The connection itself is closed too, also one kept open with nothing on it (OpenSSH's `ControlMaster`), and a forward it had registered is let go; Telepy does this on its own side, whether or not the other end answers. Until then it can do nothing new as that person: no channel to a device (`refused_direct`), no forward (`refused_forward`), no greeting. The same goes for a disabled account and for "Personal SSH keys" turned off. A computer that is a device as well (its device key is also your personal key) keeps its tunnel and loses only what it did as you. Deleting a key is what you do when a laptop is lost, so it has to end what that laptop already has open, not only what it would start next.

### Tunnel names follow OpenSSH's rules

A tunnel name doubles as a host name in ssh_config, so it follows OpenSSH's rules: letters, digits and `.` `_` `-`, starting and ending with a letter or digit, not digits alone, not an IP address, at most 63 characters, and unique ignoring case. Why everything else is out:

- A space splits one name into two in ssh_config, and OpenSSH 9.6 and later refuse it on the command line.
- `%` would be expanded like `%h`.
- `* ? ! ,` are pattern characters, and `#` starts a comment.
- `@` and `:` are Telepy's own: `<tunnel>@<account>` and `<tunnel>:<path>`.
- A name of digits alone is an address to ssh (`42` is handed on as `0.0.0.42`) and a tunnel's number to Telepy's commands (`telepy ssh 42`). A tunnel that already had such a name keeps it.
- A name becomes the `Host` in the ssh config of everyone who installs it. So a name that looks like an IP address (`10.0.0.5`, `1.2`, `0x1F`) is out: with a tunnel called `10.0.0.5` installed, `ssh 10.0.0.5` meant for that machine would reach the tunnel. `localhost` is out for the same reason.
- The `Host` written into a config drops a `-` at the end of a name, so `github.com-` would be written as `Host github.com`. A new name therefore ends with a letter or a digit, so the `Host` written for it is the name itself. Three things can still be added around it: your alias prefix in front, `-<account>` when you ask for several accounts of one device, and `-2` when another `Host` in the same config already has that text.

**Names your server keeps for something else.** No rule can know which names are real hosts where you work. An administrator lists them in **Site settings → Devices & network → Names no tunnel is given**: one name per entry, with `*` for any run of characters (`*.corp.example` covers `git.corp.example` and `a.b.corp.example`, but not `corp.example` itself), upper and lower case counting as the same. A new server starts with `github.com`, `gitlab.com` and `bitbucket.org` on the list, since a tunnel called `github.com` would make `git@github.com` on your computer go to that tunnel's device. The list is asked when a name is given (create, rename, join). A tunnel that already has a listed name keeps it and keeps working. A device whose hostname is on the list joins under another name: the first part of the hostname (`git` for `git.corp.example`), or `device-` in front.

**The names a config adds are shown before you copy it.** Every place that hands you a config command (the SSH config dialog of one tunnel or of several, the setup step on the Commands page and on a tunnel's page, the last step of the create wizard) lists the device names the command adds. Each becomes a word on your computer that ssh, scp, rsync and git take to mean that device, whatever else carries that name. A name ssh reads as an IP address, `localhost`, and a name on the administrators' list are marked there with what follows from it: these come from tunnels older than a rule, from names listed after the tunnel got them, or from your own prefix. A tunnel shared with you was named by its owner, so this is where you see what you are about to take on.

If one of the names is also another machine you connect to, **Add a prefix** beside the list puts a prefix of your own in front of every device name of this server (`work-` gives `ssh work-pi`). It is your setting: the tunnel's name and what anyone else sees stay as they are. Names you added before the change stay in your ssh config until they are removed, and the dialog then shows the command that removes them. `telepy config install` and `telepy config update` say the same about a marked name, also with `--print` and `--check`, so before anything is written.

A block you wrote yourself that goes through one of those names stops connecting once the name is gone; a LAN host pasted from the Network page is one, with its `ProxyJump <device name>` line. Telepy never edits your own blocks, so the removal commands of the dialog, `telepy config update` and `telepy config remove` name such hosts: the dialog's commands those in `~/.ssh/config` and `~/.ssh/telepy.conf`, telepy those in every file your ssh config brings in. They read `ProxyJump` lines and the plain `ProxyCommand ssh -W %h:%p <name>`; any other `ProxyCommand` is a shell command and is not read. Point the host at a name that exists. After a rename or a new prefix, the block copied again from the Network page goes through the new name; with several accounts of the device installed, add the account to that name yourself (`ProxyJump nas-pi`). Or do without a block: `telepy ssh <tunnel>/<host>` reaches the machine with nothing in your ssh config.

Names from before a rule keep working. Where ssh could not use the name as a host name (characters that are out, digits alone, `1.2`, `localhost`), the generated config writes `HostName localhost` / `Port <number>`; any other (`10.0.0.5`, a listed name, a name that ends with `-`) keeps its name there. For a name with characters that are out, the web UI also suggests a rename to the owner. A name that only the newer rules or the list would refuse is left alone.

### Several Telepy servers in one ssh config

- The server block's alias is `telepy-<domain>-<port>` (the same string as its `HostKeyAlias`), one per Telepy server, so several servers can share one config without stepping on each other.
- The install command removes the older shared `telepy-ssh-server` block only when it is sure the block belongs to this server and nothing else uses it.
- When two servers both have a device with the same name, the install command checks which server the existing block's ProxyCommand goes through. If it is another server's, the block is kept, not overwritten, and the command lists the names it kept.
- Give one of the servers a "Name prefix" (the personal setting `ssh_alias_prefix`, for example `work-` → `ssh work-pi`), and both can live side by side.

### Where the blocks go

The install command (and `telepy config install`) writes Telepy's blocks into `~/.ssh/telepy.conf` and puts one `Include telepy.conf` at the very top of `~/.ssh/config`. ssh keeps the first value it reads for each option, so a `Host *` with your own defaults at the end of the file can't override Telepy's host-key pinning or keepalive. The Include is added once, and one you wrote yourself before the first `Host` counts. Blocks an older version wrote into `~/.ssh/config` move to `telepy.conf` the next time you run it, and both files keep a `.bak`. VS Code's Remote - SSH lists the hosts from the included file too.

## Trusting the right machine

A device can't tell Telepy users apart: it only sees a service key it trusts. So Telepy has to make sure of three things itself: the machine on the other end is the one it met before, it belongs to one account, and it trusts only its own tunnel's key.

### Pinning the device's host key

Every time the backend connects to a device, it checks the host key the device's sshd presents.

- **First login**: the key is recorded (trust on first use) once Telepy has actually logged in. Usually that is the backend's own check login right after the device joins. Reaching the SSH server is not enough: a tunnel pointed at a machine nobody can log in to records nothing, so it cannot take the machine away from its owner.
- **A different key later**: the handshake is refused, the new key is kept as pending, and the owner and sharees are notified.
- **What to do**: the owner or an ADMIN opens the tunnel's page, goes to "Keys & identity" → "Device identity", compares the fingerprint with the device and clicks "Trust this key". "Forget" clears the pin, so the next connection records the key afresh.

Why bother: whoever holds a tunnel key can point its `-R` at their own sshd and pose as the device. They would catch terminal input, uploaded files and remote-desktop passwords. With the pin, the impostor is stopped at the handshake, and the service-key login is never sent.

Laptops check the device the same way. In the generated ssh config, the device block uses `UserKnownHostsFile ~/.ssh/telepy_known_hosts` and `HostKeyAlias <server alias>-device-<tunnel id>`:

- Once Telepy has pinned the key, the block says `StrictHostKeyChecking yes`, and the pinned lines sit in the same file as the server's. The install command, `telepy config install` and `telepy ssh` all save them together.
- Before Telepy has pinned it, the block says `accept-new`: the laptop records the key on its first connection and refuses a different one afterwards.
- After the owner trusts a new key, laptops have to re-run the install command once.

The device block used to say `StrictHostKeyChecking no`, so a tunnel pointed at someone else's sshd would take a laptop's `ssh <device>` straight there.

### One owner per machine

When every device trusted one site-wide service key (as older versions of Telepy had it), whoever can point a tunnel at a machine's sshd could log in with their own tunnel's account list, root included. Pointing is easy: `-R <port>:<that machine>:22` from any account on the machine, or from the same LAN or VPN. The pinned host key stops this, because it doubles as the machine's identity.

**Before pinning, Telepy checks who else trusts the same key.**

- Another account's tunnel: the handshake is refused. The error starts with `device managed by another account`; the API and remote desktop report the code `device_claimed`.
- The refused tunnel logs `claim_refused`. The machine's own tunnel logs `claim_attempt`, and its owner and ADMIN sharees get a `DEVICE-CLAIM-ATTEMPT` notification, once per key.
- "Trust this key" and "forget, then reconnect" follow the same rule, so neither is a way around it.
- Your own other tunnel: pinned as usual, and `GET …/host-key` lists it under `same_machine`.

**The join script sends the host key at registration** (`ssh-keyscan` on the device itself).

- A machine that belongs to another account is refused before the tunnel is created (409). The message suggests asking the owner for a share, or regenerating the host key if the machine is a cloned VM.
- Your own other tunnel comes back as `SAME_MACHINE_AS`, and the web UI points it out.
- The keys it sends are only a claim until a connection proves them. Anyone can paste another machine's public host key, so a sent key is recorded as unverified: it isn't a pin and claims no machine. Telepy's own test login a few seconds later pins the key the device really presents, and clears the rest.
- On a rejoin, sent keys are recorded only when nothing is pinned yet. If every key changed, the check at connect time refuses it.

**More rules in the same spirit:**

- Device keys are unique across the site, whatever the comment or owner. A device key can't be another person's personal key (your own is fine: the computer you work from can be a device too) or a service key, because the gateway recognises only keys, and the tunnel registered first would be treated as that key's device.
- Laptop SSH through the gateway needs at least one allowed account: a sharee with none can't open a channel to the device's sshd. The allow-list is the only boundary; ADMINs manage it, so they are the exception.

When a tunnel is deleted, its pin goes too. The machine has no owner again, and the next tunnel pointed at it pins it. Delete always removes the tunnel's own service key from the device, so the machine really leaves Telepy.

### One service key per tunnel

Pinning keeps out someone else's machine; per-tunnel keys pull out the root of the problem. Older versions had one service key for the whole site, trusted by every device. That key is gone: Telepy no longer creates it, logs in with it, or looks for it on devices. Now:

- Each tunnel generates its own ed25519 key pair the first time it needs one.
- The private key is sealed with a key derived from `SECRET_KEY` and stored in the database.
- The public key (`… telepy-tunnel-<id>`) goes to the wizard, the one-command join, the Docker scripts and the tunnel's page. The device authorises only that one.

How it plays out:

- **Login**: the tunnel key, and nothing else. A device that doesn't hold it can't be logged in to; the error says so and asks you to authorise the device again (wizard step 3, or the one-command join). A login with the tunnel key marks that account as verified, and the key sync installs the tunnel key into every other login account it can reach.
- **Deleting a tunnel** always removes its own key from the device.
- **No collisions**: a tunnel's service public key can't be registered as a device key or a personal key.
- **Coming from an older version**: a line of the old site-wide key (`… root@telepy-web`) that is still in a device's `authorized_keys` is an ordinary unknown key to Telepy now. It lets nobody in through Telepy; remove it in the device key panel, or by hand.
- **LAN hosts**: on a hop to a machine behind the device, "Telepy's key" is the tunnel key alone. A LAN host that doesn't trust it needs the tunnel key added (the terminal's Service Keys button shows it), or use a password or a saved login. Unless you own the tunnel or are its ADMIN, "Telepy's key" logs in only as one of the accounts allowed to you, the device itself included.

> [!WARNING]
> Changing `SECRET_KEY` makes the sealed keys unreadable, and Telepy can't log in to those tunnels' devices until the previous value is back: there is no other key to fall back on. `doctor`'s `tunnel keys` check fails and reports how many. This doesn't apply to a server that ran without `SECRET_KEY` (the old public default): when it first starts this release, or when you set a key for it, everything sealed is re-sealed under the new key automatically.

## One shared connection per device and account

A fresh SSH login for every click would be slow, and the device's auth log would start to look like a break-in attempt. So the backend keeps **one SSH connection per tunnel and OS account** and opens channels on it.

- Telepy users who are allowed the same OS account share one connection, each with their own channel. Permissions are still checked before anything is borrowed.
- The connection opens on first use and runs entirely inside the backend: a forwarded-tcpip channel on the device's tunnel, with the SSH handshake to the device's sshd on top. If several requests arrive at once, only one handshake runs and the rest wait for it.

### Session limits (MaxSessions)

OpenSSH's MaxSessions limits only session channels (shell, exec, sftp), not direct-tcpip, so that is all the pool counts.

- Session channels are terminal tabs, exec, device key lists and the macOS name resolver.
- At most 8 run on one connection at once. sshd's default MaxSessions is 10, and 2 stay spare: the device frees a slot only after it has handled our close (a shell has to exit first), so reusing a slot the instant it comes back can be refused.
- If a device sets MaxSessions lower and refuses a channel, the pool remembers how many that connection really holds and opens a second connection. The learned limit expires after 2 minutes, since a refusal may be momentary.
- Features that open only direct-tcpip (the remote browser's SOCKS, remote desktop and RustDesk, the LAN hop) take a lease instead: it keeps the connection from being reclaimed but takes no slot. They used to take one slot each, so a remote browser plus a remote desktop left terminal tabs two slots short.

### Files share one sftp channel

SFTP requests are numbered, so many people can use one channel at once. Each connection opens just one sftp channel, and SFTP REST and every file manager go through it.

- **Benefit**: no reopening a channel, requesting the subsystem and running INIT for every request, which costs several round trips over the tunnel. However many file managers are open, they take one slot.
- **Cost**: the device's sftp-server handles one request at a time, so one stuck request (say, on a hung network drive) makes everyone wait.
- **Safety net**: the backend counts requests sent and replies received. If the channel closes, or requests are waiting and nothing arrives for 15 seconds, the channel counts as broken and the next borrower gets a fresh one. A file manager whose directory listing fails swaps in a new channel and retries once.
- **Idle**: after 5 minutes unused, the sftp channel is closed and its slot returned, even if the connection itself is still busy.
- **No sftp subsystem**: when the device refuses it, the file manager falls back to exec as soon as the refusal arrives, instead of waiting out SFTP's 10-second start-up timeout.

### Idle connections, tabs and offline devices

- A connection that nothing is borrowing and that has been idle for more than 5 minutes is closed (checked every 30 seconds).
- When the device disconnects, its connection invalidates itself, open terminal tabs are closed, and the next use reconnects.
- A terminal tab is a channel, and closing a tab closes only that channel. Under the old design, one `killpg` could hit the shared ControlMaster and close every tab at once, which was efficient in the wrong direction.
- An offline device gets close code 4005 right away, with no waiting for a timeout.

### Macs and host names

Apple's `sshd-session` has a sharp edge. When it receives a direct-tcpip whose target is a **name**, its privilege-separated child calls getaddrinfo after fork and aborts, taking the whole SSH connection with it.

Chromium always sends names through SOCKS, so the remote browser hits this the moment it opens a page. On a shared connection, the terminal tabs and file manager for that device and account would drop with it. So before the SOCKS proxy or the LAN hop opens a direct-tcpip, the backend:

- asks each connection's OS once (`uname -s`);
- on Darwin, resolves the name **on the device** with `/usr/bin/dscacheutil` (IPv4 first; internal and `.local` names work as usual) and opens the channel to the IP;
- on other systems, hands the name to the device as before, the same as `ssh -D`.

The details on a Mac:

- The same name looked up at the same time runs once, and at most 2 lookups run at once. Each borrows a session channel, so they count toward the limit above.
- Answers are cached for 60 seconds, and failures for 10.
- If a name can't be resolved, that CONNECT fails. The name is **never** handed to Apple's sshd.

### What sharing saves

For the same device and account, there is no handshake from the second operation on. Measured in the tests:

- 5 directory listings in a row: 1 login, 1 sftp channel
- 12 requests at once: 1 login, 1 sftp channel
- 3 terminal tabs plus the file manager: 1 login
- 10 leases plus 8 session channels: 1 login
