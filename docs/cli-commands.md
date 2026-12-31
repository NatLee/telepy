# Everyday `telepy` commands

<p align="center"><b>English</b> | <a href="./cli-commands.zh-TW.md">繁體中文</a> | <a href="./cli-commands.ja.md">日本語</a></p>

What you do with `telepy` day to day. This page is part of the [CLI guide](cli.md), which covers installing and signing in; the VPN and the scripted browser are in [A device's network](cli-vpn.md), and the commands with the scope each needs are in the [command reference](cli-reference.md).

## Everyday commands

![How the CLI reaches your devices](images/en/cli-flow.png)

A target is a tunnel, optionally with a device account: `box` uses the tunnel's default account, `box@pi` uses `pi` (`pi@box` works too). `telepy <command> --help` lists every option of a command and ends with its examples; `telepy examples` lists them by topic to look through (typing searches): Enter opens an example as a page with the path its commands take, what each part of the command is and what a run prints; ← and → go to the previous or next one in its topic, Esc back to the list, and Enter prints it. It also takes a topic (`telepy examples forward`), a command (`telepy examples lan wake`) or any words (`telepy examples copy folder`). In a terminal they are filled in with your own device names.

Not sure what the command is called? Run `telepy` with nothing after it. In a terminal it lists the commands in the groups of `telepy --help`; typing searches their names and what they do, and Enter picks one. A command that has subcommands (`lan`, `config`, `keys`) asks one level further, where Esc goes back. The command you arrive at then runs as if you had typed it: a device, a host or an id it can list is asked next, and a command that needs something no list has (`exec` wants a command to run) shows its help with examples. Esc at the top leaves the list and prints what `telepy` alone always printed, the plain list of commands; Ctrl+C just leaves. `telepy --help` is always plain text: help should scroll back, copy and pipe.

Forgot what a device is called? Leave the tunnel out of `telepy ssh`, `sftp`, `status`, `vpn`, `proxy`, `forward`, `run`, `keys check`, `share add` (and `edit`, `rm`) or a `telepy lan` command (all but `lan add`) and pick it from a list:

```
$ telepy ssh

  Choose a device for ssh                      2 of 13 devices

  › rpi

  ❯ natlee-rpi5  ● online     8 ms  home
    rpi-garage   ○ offline  3d ago  home

  ↑↓ move    Enter connect    Esc cancel
```

↑ ↓ move, ← → turn a page, typing filters by name or label, Enter picks, and Esc or Ctrl+C cancels (exit code 130). While you type the beginning of a name, what's left of it is shown dimmed, and Tab fills it in (what the names have in common first, like a shell does). The list has the whole window to itself, the way `less` does, and what was there comes back when you are done. A tunnel with several accounts and no default asks for the account next. Afterwards the full command is printed (`→ telepy ssh natlee-rpi5@pi`), ready to be typed again (what follows `--` is shown as `…`, in case there is a password in it). Offline devices are listed last; only `status` can pick them. With only one tunnel, `status` and `vpn` use it without asking which.

A pick does not start things behind your back. `vpn`, `forward`, `proxy`, `lan scan` and `recordings play` first show how they are about to work: each setting, its default, and what else it can be, with the option that says so on the command line.

```
  telepy vpn › nas

❯ What goes through  ‹ everything --all ›                            default
                       Websites see the device's address. The network
                       you are on and the connection to Telepy stay as
                       they are.
                       or the networks behind it --lan-only
                          another <network>

  Telepy's carrier   ‹ used if the device has it ›                   default
                       A small Telepy program there, so ping and UDP
                       work too. It runs only while the VPN does.
                       or not used --no-carrier

  Only try it        ‹ no ›                                          default
                       It starts, and runs until you press Ctrl+C. …
                       or yes --check

  Will run: telepy vpn nas@pi
  More options: telepy vpn --help

  ↑↓ move    ←→ change    Enter start    Esc back
```

Enter starts it as shown, ← → change the highlighted setting, and Esc goes back to pick something else. What you change ends up in the command that is printed, so next time you can type it and skip the page. A command that already names its device never shows it (with `forward`, the device and what to reach). Nobody has to press Enter in a container either: `telepy vpn` with a token that has a single tunnel starts at once, and so does `telepy proxy` with a tunnel token. What the command line already says is not listed again. The rarer options stay in `--help`.

The list appears only when somebody is there to answer. In a pipe, with `--plain` or `--json`, or when `CI` is set, a missing tunnel is handled as it always was: `status`, `vpn` and `run` use the only one there is, `proxy` prints the tunnels you may use, and anything else is an error. The other things nobody remembers are picked the same way: the host of `telepy lan wake` (and `show`, `check`, `os`, `watch`, `edit`, `rm`), the port `telepy forward` reaches, the snippet of `telepy run`, the session of `telepy sessions end`, the recording of `telepy recordings play`, the browser of `telepy browse close` / `text` / `shot`, the person or group of `telepy share add` / `edit` / `rm`, and the sign-up of `telepy admin users approve` / `decline`. A command that lacks two of them (`telepy lan wake`, `telepy forward`, `telepy run`, `telepy share add`) asks for one after the other and prints the full command once, at the end. `telepy config install` and `telepy config remove` list tunnels to tick (under **Your `~/.ssh/config`** below). `exec` and `cp` never ask: either of them on a device picked in a hurry is not a convenience.

### Find your tunnels

```sh
telepy ls                                  # NAME  HEALTH  LATENCY  ACCOUNTS  LABELS  GROUP  SEEN
telepy ls --label env=prod --online --json
telepy ls --group "Lab"
telepy status box                          # health, public and LAN addresses, uptime, device facts and warnings
```

### Add a device

```sh
telepy join                                # add this computer: asks first, uses sudo where it has to
telepy join --no-sudo --name lab-pi        # as a service of this account, under a name of your choice
telepy join --print                        # the one-time command to paste on the device, alone on standard output
telepy join --print --no-sudo              # for a user service instead of a system one; --docker / --compose for a container, --windows for a Windows PC, --openwrt for a router
telepy join --print --name lab-pi --wait   # then wait until Telepy has logged in through the new tunnel
telepy join status <id>                    # waiting, registered, connected, verified or failed
telepy join wait <id>                      # follow it again, e.g. after Ctrl+C
telepy join cancel <id>                    # only while nobody has used it
telepy rejoin box --print                  # set box's tunnel up again on its device, with its own key
telepy rejoin box --now                    # have Telepy run it on box, through box's own tunnel
telepy rejoin box --here                   # the same, on box itself
telepy rm box                              # delete box for good: shows what goes with it, then asks for its name
```

Run `telepy join` on the computer you want to add. It says what it is about to do and asks before it does it (`--yes` skips the question), runs the same script as the web's one command, and exits 0 once Telepy has logged in through the new tunnel. Run it as yourself, not with sudo: it asks for sudo itself when the tunnel becomes a system service, and `--no-sudo` makes it a service of your account. On Windows an administrator is asked for permission and the tunnel starts with the computer; for a standard account it starts when you sign in. If the script stops, or you press Ctrl+C or close the terminal before the computer starts to register, the join is cancelled. On Linux and macOS, closing the terminal after that still finishes the install; on Windows, keep the window open until it is done.

It only ever adds. When your account on this computer already has a tunnel, `telepy join` changes nothing and names it: setting that one up again is `telepy rejoin <tunnel> --here`, or `--now` from anywhere.

`telepy join --print` is for another device. It prints the command that **Tunnels → Create Tunnel → One command** gives you on the web, so [One-command device join](device-join.md) explains what it does on the device. It works once and expires after 30 minutes. Only the command goes to standard output, so `telepy join --print | pbcopy` copies just that line; the id, when it expires and whether it needs sudo go to standard error. `--json` prints `id`, `expires_at`, `level`, `transport`, `tunnel` and `command`, nothing else. The command holds a one-time secret, so keep it out of logs until it has been used. `--via ssh` or `--via web` keeps the device to one of Telepy's ports; the default is `auto`.

`--wait` and `telepy join wait` exit 0 once Telepy has logged in through the tunnel, and 1 when the join failed or expired. Ctrl+C stops waiting and leaves the command working. A join command survives a restart of the Telepy server. If Telepy stops knowing one before it expires (it was cancelled, or an older server that kept join commands in memory restarted), the wait says it can't tell how it went rather than calling it a failure, and for a rejoin it shows how the tunnel is doing now.

`telepy rejoin <tunnel>` is for a device whose tunnel broke. Its command only accepts that tunnel's key: it never adds a tunnel and never changes the key. When Telepy last saw the tunnel running as a user service, the command comes without sudo, and it says so. Only the tunnel's owner can rejoin it.

In a terminal you can leave out what you don't remember. `telepy rejoin` lists your tunnels to pick one (those that are not yours are greyed out, and say why), and then asks how: `--print`, `--now` or `--here`. `--print` is the first, the one that changes nothing on the device. A way that cannot work right now (`--now` for a device that is offline) is greyed out too. After a pick, `--now` and `--here` ask once more before they restart the tunnel, and want a `y`: Enter alone is a no there, so pressing it twice by accident changes nothing. `telepy rm` lists the tunnels you may delete; picking one is not the confirmation, you still type its name. With `--yes` nothing is listed: a pick and one Enter would delete a tunnel. The full command is printed afterwards (`→ telepy rejoin box --now`), and in a script nothing is asked.

`telepy rejoin <tunnel> --here` does it on the computer you are at, which has to be that tunnel's own device. It asks first, like `telepy join`. It refuses over SSH, because your shell may be running through that very tunnel and would be cut off half way: use `--now` then.

`telepy rejoin <tunnel> --now` has Telepy run that rejoin on the device itself, through the tunnel it is about to replace. It works for Linux and OpenWrt devices, and for Windows PCs whose tunnel starts with the computer (one that starts when somebody signs in can only be set up again in that session). Telepy logs in as root for a system service, or as the account that runs a user service, and that account must be one of the tunnel's login accounts. The token goes to the device in a private file, never on a command line. The tunnel restarts while it runs, and the new service is only counted once it logs in with this rejoin's tag. It runs once and is never retried. When it fails, the CLI prints the last lines from the device and `telepy rejoin <tunnel> --print` as the way back. It needs `ssh:exec` as well as `tunnels:join`.

Join commands need the `tunnels:join` scope. The browser sign-in asks for it, but the approval page leaves it unticked: tick it when you run `telepy login`, or use an API token with `tunnels:join` (or `tunnels:manage`). Without it, `telepy join` says which command gets it.

### Share a tunnel

```sh
telepy share ls                                 # who can use the tunnels you manage
telepy share ls box --members                   # one tunnel, with the people in each group
telepy share ls --who alice                     # the tunnels alice can use
telepy share add                                # pick a tunnel and a person; the rest is one page
telepy share add box alice --account pi         # alice can sign in to box as pi, until you take it back
telepy share add box group:ops --permission edit --account pi --for 8h   # a whole group, for one shift
telepy share edit box alice --permission admin  # only what you write changes
telepy share edit box alice --until never
telepy share rm box alice                       # stop sharing
```

The other person uses their own Telepy account and their own SSH key, so there is nothing to send them. What you give has three parts:

- **Permission** (`--permission`): `view` shows them the tunnel and whether it is online, `edit` lets them change its settings too, and `admin` is every account on the device, later ones included, plus sharing and deleting the tunnel. The default is `view`.
- **Can sign in to** (`--account`, once for each, or `--no-accounts`): the accounts on the device. This one has no default, because no guess would be a safe one. It only needs no answer with `admin`, which is all of them, and on a tunnel that has no accounts yet: nobody can sign in there, so the permission alone counts (`view` sees the tunnel, `edit` changes its settings too).
- **Access ends** (`--for 8h`, `--until 2026-12-31` for the end of that day, `--until 2026-12-31T18:00`, or `--until never`): leave it out and access lasts until you take it back.

When access ends or you take it back, their connections through Telepy close, and the keys Telepy put on the device for them come off. It takes away only what it put there: a key somebody added by hand stays.

In a terminal you can leave out what you don't remember. The tunnel and the person come from a list each, and the rest is one page:

```
  telepy share add › nas › grace (grace@example.com)

    Permission      ‹ view ›                                          default
                      They see the tunnel and whether it is online, and can't
                      change its settings.
                      or edit --permission edit · admin --permission admin

  ❯ Can sign in to    pi                                         --account pi
                      Only the accounts that are ticked. With none, they see
                      the tunnel and can't sign in to it.

    Access ends     ‹ when you remove it ›                            default
                      or in 1 hour --for 1h · in 8 hours --for 8h
                         in 1 day --for 1d · in 7 days --for 7d
                         in 30 days --for 30d · another --until <date>

  Result: grace can sign in to nas as pi, until you remove it
  Will run: telepy share add nas grace --account pi
  More options: telepy share add --help

  ↑↓ move    Space choose    Enter share    Esc cancel
```

The **Result** line says what it all comes to, and Enter agrees to exactly that, so nothing is asked a second time. The exceptions are when it stopped being true or you couldn't see it: somebody changed the sharing while the page was open, or the window was too small for all of it. Then you get how things are now and how they would be, and a question. `telepy share edit` opens the same page, filled in with what they have now.

**When it asks first.** A change that only reaches the person you named is simply made. When it reaches others too, such as the people in a group they shared the tunnel with, or a tunnel token they made that would stop working, you get the list and a question, and Enter alone is a no. The same when an end you set gives them more, not less: once your share with `bob` is over, a group `bob` is in takes over, and that one gives more than if you had changed nothing. With `edit` and `rm`, `--keep-token <name>` keeps such a token and makes it yours. In a script the same list goes to standard error, nothing is done, and the exit code is 2 until you add `--yes`. If somebody changes the sharing between the list and your answer and the list no longer holds, nothing is done either: you get the new one.

**Still in through a group.** If `bob` is also in `group:night-shift`, and that group has `box`, stopping your share with `bob` doesn't lock `bob` out: from then on what the group gives applies, which can even be more. `telepy share rm` says so, tells you how to really keep them out (for a group of yours: `telepy share group edit night-shift --remove bob`), and asks. A script has to write `--back-to-group` there. `--yes` isn't enough, because a script that only thinks it locked somebody out is the expensive kind of wrong.

**Tunnels that ask for step-up.** Giving anyone more access to one of those works only on the web, where Telepy can ask you to confirm it's you; the command prints the address. Taking access away works from anywhere.

**If an admin turned sharing off for you.** You can still take back what you gave: make a share smaller, stop it, take people out of your groups. Nobody can be given more, and the pages say so before you press Enter.

`telepy share ls` needs `tunnels:read`, and the others need `tunnels:share` as well. `telepy login` doesn't ask for that one. The first `telepy share add` signs you in again to ask for it, and on the approval page you tick **Share tunnels** yourself. A [sign-in with a code](cli.md#sign-in-with-a-code) can't get it: use the browser sign-in, or an [API token](cli-tokens.md#sharing-with-a-token). Every change you make this way also sends you a notice, so one you didn't make doesn't go unnoticed.

### Answer an access request

Somebody who can already use one of your tunnels may ask for more of it in the web app: another account, or a higher permission, for a while. The web app tells you, and you can answer from here:

```sh
telepy share requests                           # what waits for your answer, the oldest first
telepy share requests box                       # for one tunnel only
telepy share approve                            # pick a request; the page asks one thing, for how long
telepy share approve 12                         # says what they get and until when, then asks
telepy share approve 12 --for 8h                # longer or shorter than they asked, from 15m to 7d
telepy share decline 13                         # what they have now stays as it is
```

```
  12  carol wants to sign in to office-pi as root, for 3 days  3 hours ago
      “on call this weekend”
  13  erin wants edit on office-pi, for 1 day                  5 minutes ago
      no reason given
  Answer one: `telepy share approve 12` or `telepy share decline 12`
```

The words in quotes are theirs. Telepy passes them on and doesn't vouch for them.

A number doesn't show what you would be agreeing to, so `approve 12` spells it out and asks; a script answers that with `--yes`. What you approve ends by itself, and what you shared with them stays. Declining asks nothing: they see the answer in the web app and can ask again. When another ADMIN was faster, or they took the request back, you are told who it was and nothing changes.

`telepy share ls` shows how many requests wait for each tunnel. On one that asks for step-up, only the web can approve, as with everything that gives more; declining works from anywhere.

### Groups of your own

If you keep sharing with the same people, put them into a group and share with that:

```sh
telepy share group add ops carol dave           # make one; nothing is shared with it yet
telepy share add box group:ops --account pi     # now everybody in it can use box
telepy share group ls                           # who is in your groups, and what is shared with them
telepy share group edit                         # pick a group, then tick who is in it
telepy share group edit ops --add erin --remove dave
telepy share group edit ops --name on-call      # the shares stay, under the new name
telepy share group rm on-call                   # the group goes, the tunnels stay
```

Whoever joins a group gets every tunnel shared with it, and whoever leaves loses what came through it. Which tunnels those are doesn't show in the command, so you see it before you answer:

```
ops will change like this:
- add erin
    office-pi: no access → view, pi
- remove dave
    office-pi: view, pi → no access
Apply it? [y/N]
```

A group that no tunnel is shared with has nothing to show and is changed at once. A script adds `--yes`. If one of the names can't be found, nobody is added or taken out. A half-changed group is usually discovered on a Friday evening.

These are the groups you made. The ones admins keep, and the ones other people put you in, aren't yours to change. A sign-in that is limited to some tunnels can't touch groups at all, because a group may reach the other ones too.

### SSH, scp and sftp

```sh
telepy ssh box                             # the tunnel's default account
telepy ssh box@pi -- uname -a              # <tunnel>@<account> (pi@box works too)
telepy ssh box -N -L 8080:localhost:80     # forward a port, no shell (see Port forwarding)
telepy ssh box -i ~/.ssh/id_work           # a specific key for both hops
telepy ssh box --ssh-opt "-o ServerAliveInterval=30"   # any other ssh option (repeatable; scp / sftp take it too)
telepy ssh box/nas                         # a shell on a machine behind box: its label or address from `telepy lan ls`
telepy ssh box/                            # pick one of them from a list
telepy ssh box@pi/admin@192.168.1.20:2222 --ssh-opt "-i ~/.ssh/nas_key"   # the device account, the login, the port, a key just for that machine
telepy scp ./build.tar.gz box@pi:/tmp/
telepy scp -r box@pi:/var/log/app ./logs
telepy sftp box@pi
telepy rsync -az ./site box@pi:~/   # rsync's own options; telepy's (--identity, --ssh-opt, --via) go first
```

These run your system's OpenSSH and log in with **your personal SSH key**, through Telepy's gateway and the tunnel. It is the same path the web's **SSH config** dialog sets up.

`telepy rsync` hands your system's rsync that same ssh as its `-e`, so rsync has to be installed on the device too. rsync keeps its own `-i` (`--itemize-changes`), so the key option is `--identity` there, and an `-e` of your own is refused because it would go around Telepy.

Two files go into `~/.ssh/telepy/` (move that folder with `TELEPY_SSH_DIR`):

- `<alias>-<tag>.conf`: the generated config, whose ProxyCommand points back at that file. The tag stands for how you connect: server, tunnel, account, key, `--via` and which telepy;
- `known_hosts-<server>-<tunnel number>`: the pinned host keys of Telepy's gateway and of that device.

So several connections at once, or a VPN that reconnects, never overwrite each other's files. Then telepy starts OpenSSH with `-F`. Your own `~/.ssh/config` stays untouched.

When this opens a shell on a terminal, the line `… Connecting to box as pi` stays on screen while ssh signs in: to Telepy first, then to the device. That is two whole SSH handshakes, so the further away the device, the longer it takes. Commands, `-N`, `--plain` and pipes don't print the line. The first time you go to a device takes a moment longer, because telepy has to find out which one you mean; after that it remembers where it went and asks everything in one go.

**A shell's connection stays for five minutes.** When you leave `telepy ssh box`, the signed-in connection waits in the background, and a `telepy ssh box` within the next five minutes uses it instead of signing in twice again. The line on screen then says `(signed in 2 minutes ago)`. A connection is only ever used by one window: a second window to the same device, opened while the first is still open, signs in on its own, so when one drops the other stays. Telepy's session list shows a kept connection until it ends. telepy still asks Telepy every time before it connects you, and losing access or **End** in Telepy cuts a kept connection like any other. Signing out ends them too; a window still open on one goes on until you close it.

If your groups on the device changed meanwhile (you just added yourself to `docker`), telepy notices and signs in again by itself. For anything else that only a new sign-in picks up, there is `telepy ssh box --new`. `TELEPY_SSH_KEEP` sets the minutes, and `0` turns it off. Only shells are kept: commands, forwards, `--ssh-opt`, and tunnels that ask you to confirm it's you connect as before, as do `--no-check` and a key named from the folder you are in (`-i ./key`), and so does everything on Windows. With a key you have to touch, none is started in the background.

### Copying with telepy scp

On a terminal, `telepy scp` shows one progress for the whole copy instead of a line per file:

```
⠹ scp  project  ━━━━━━━━━━━━━─────────────   51%  44.6 MB / 87.3 MB · 30.7 MB/s · 1.4 s left
  32 / 128 files · src/assets/note-019.md
```

and leaves one line behind, however many files there were:

```
✓ scp  project → box:~/project (128 files, 87.3 MB in 2.9 s)
```

- **Signing in is still your system's ssh**, so passwords, passphrases and host keys are asked for as always. telepy does the copying after that.
- **A file is replaced only once all of it has arrived.** Until then it grows next to the target as `.telepy-….part`. Press Ctrl+C, lose the network, close the window: the old file is still the old file, the unfinished part is removed, and telepy says how many files made it. (If the connection is gone, so is the way to tidy up the device; then it tells you what was left there.) Where a file can only be written in place, because the folder takes no new files or the file is somebody else's, telepy says so if that one ends up incomplete.
- **One bad file doesn't stop the rest.** What could not be copied is listed with the reason, and the exit code is 1.

Your system's `scp` still does the copying, exactly as before, when nobody would see the progress or it could not be drawn: into a pipe or a file, with `--plain`, on a terminal that takes no cursor codes or isn't in UTF-8, or with an option only `scp` has (`--ssh-opt -p`, `--ssh-opt "-l 800"`). A device without SFTP gets `scp`'s older protocol; telepy tells you when that happens.

### Syncing with telepy rsync

`telepy rsync` leaves the copying to your system's rsync and, on a terminal, draws what rsync reports the way `telepy scp` does:

```
⠼ rsync  site  ━━━━━━━━━━━━━━━━━━━─────────────────   54%  46.5 MB · 30.2 MB/s · 1.3 s left
  116 / 130 checked, 114 copied · site/assets/page-072.png
```

```
✓ rsync  ./site → box:~/ (128 files, 85.1 MB in 2.9 s)
```

When everything was up to date already, that line says that nothing had to be copied.

- **What the percent counts.** The size copied, out of everything. When it turns out that most files haven't changed, it counts the files checked instead, because "0% of 40 GB" says little about a sync with three files to send. The rsync that comes with macOS, and any before 3.1, only report one file at a time; with those the percent goes by files.
- **Ctrl+C goes to rsync**, which cleans up after itself as always. Run the same command again and it goes on from there. The exit code is rsync's, always.
- **If you'd rather have rsync's own output, ask for it.** With `--progress`, `-P`, `--info`, `-n` or `-q`, into a pipe or a file, or with `--plain`, you see exactly what rsync prints. `-v` still lists the names, above the progress.

### Browsing with telepy sftp

On a terminal, `telepy sftp` gives you a prompt on the device. You sign in once, and everything you do there uses that connection:

```
$ telepy sftp box@pi
… Connecting to box as pi
Connected to box as pi. `help` lists the commands, `exit` leaves.
box:~> ls
app/   logs/   site/   backup.tar.gz   notes.md
box:~> cd site
box:~/site> get -r assets
✓ sftp  assets → ./assets (128 files, 87.3 MB in 2.9 s)
box:~/site> put new.css
✓ sftp  new.css → box:~/site/new.css (4 KB)
box:~/site> exit
```

- **The commands are sftp's own**: `ls`, `cd`, `get`, `put`, `rm`, `rename`, `mkdir`, `chmod` and so on, with wildcards and the usual options (`-r` for folders, `-p` to keep times and permissions). The ones that start with `l` (`lcd`, `lls`, `lpwd`, `lmkdir`) work on your computer, and `!` runs any command there. `help` lists them all, and `help ls` explains one. As in any sftp, `rm` doesn't ask twice. It doesn't ask once, either.
- **Copies are `telepy scp`'s**: the same progress, and a file is replaced only once all of it has arrived. Ctrl+C stops that copy and brings the prompt back, so one mistyped `get` doesn't cost you the session. Links inside a folder are left out, as in any sftp, and the result says how many; `telepy scp -r` follows them.
- **Tab completes** commands, and names on either side. ↑ ↓ bring back what you typed before; nothing of it is kept once you leave.

Your system's `sftp` still runs, exactly as before, when the commands come from a pipe or a file, with `--plain`, and on a terminal that takes no cursor codes or isn't in UTF-8. It also has a few commands that this prompt leaves out (`reget`, `reput`, `copy`, `lumask`, `progress`, `version`): `telepy sftp --plain box@pi` gets you there.

### Your SSH key

`ssh`, `scp`, `sftp` and `forward` need a personal SSH key that Telepy knows and that the device accepts for that account. Before OpenSSH starts, telepy asks Telepy what happens to the keys this computer offers (the default key files, `-i`, and your ssh-agent), one hop at a time. When something is in the way, it says which hop and how to fix it, instead of leaving you with OpenSSH's `Permission denied (publickey)` and a `Connection closed by UNKNOWN port 65535` for good measure. In a terminal it offers to fix it on the spot:

- **Telepy doesn't know your key**: the web's Keys page opens with the key filled in, you confirm it there, and telepy waits until it shows up. No key on this computer yet? It makes one with `ssh-keygen` first. When nothing else is in the way it asks once, for the whole way in: after your click in the web it puts the key on the device for that account and connects, so there is no second question waiting when you come back to the terminal. (A tunnel that asks for step-up still wants its confirmation in the web; the page opens by itself.)
- **The key isn't on the device**: telepy puts it on the device's key list for that account only, and waits until Telepy has installed it. Say no, and ssh gets its try all the same: a device can take keys from somewhere else than that account's `authorized_keys`, where Telepy can't look. telepy doesn't ask about the same key, account and device again.
- **The tunnel asks for step-up**: the tunnel page opens and asks you to confirm it's you; telepy waits for that.

The same check and fixes are there on their own:

```sh
telepy keys                                # your keys in Telepy, and which of them this computer has
telepy keys add                            # add this computer's key (you confirm it in the browser)
telepy keys add ~/.ssh/id_work.pub --device box@pi   # a particular key, then put it on box for pi
telepy keys check box@pi                   # hop by hop: what would turn ssh away
telepy keys check box@pi --yes             # …and put your key on box's list for pi
```

```text
✓ this computer    offers 1 key: ~/.ssh/id_ed25519
✓ Telepy           knows your key "laptop"
✓ box              online
✗ pi@box           your key isn't in authorized_keys
```

The device may be offline: `telepy keys add --device` and `telepy keys check --yes` put the key on its list all the same, and Telepy installs it once the device is back. There is nothing to run again.

**Why the browser for adding a key**: a key keeps working after the sign-in that added it is gone, so a token or a CLI sign-in may read your keys and place one you already added, but never add a new one. That stays one click in the web, next to the fingerprint telepy printed. Placing a key needs the `ssh:exec` scope, which the browser sign-in has: whoever can run commands as that account could add the key there themselves anyway.

Without a terminal telepy only explains. It stops before OpenSSH when Telepy itself would turn ssh away: a key it doesn't know, a confirmation it waits for, a device that is offline. What the device thinks of your key is up to the device, so when telepy doesn't find the key there it says so and lets ssh try. `--no-check` or `TELEPY_NO_KEY_CHECK=1` skips the check, for example for a hardware token Telepy can't see.

### Web port or SSH port

`telepy ssh`, `scp`, `sftp`, `rsync`, `forward` and `vpn`, and the blocks `telepy config install` writes, try Telepy's **SSH port** first and use its **web port** when that doesn't answer. There is nothing to choose and nothing to answer: at home it is plain ssh, and on a network that only lets HTTPS out the same SSH rides inside a WebSocket (`/ws/gateway/`). `telepy` itself is the ProxyCommand for that hop, so no python3 is needed.

The SSH inside is the same either way: your key, the pinned host key, the device's own sshd. When the web port was taken, one line on stderr says so and why. The web port is then tried first for 30 minutes, so the SSH port's timeout (about 6 seconds) isn't paid on every connection, and after that the SSH port gets its turn again. A connection already on the web port stays there when the SSH port comes back, so an editor's session isn't cut halfway through a save.

`telepy doctor` shows what is set up and which port is in use right now:

```text
✓ telepy ssh      on its SSH port, and through its web port when that
                  doesn't answer (carried by telepy)
✓ ssh config      on its SSH port, and through its web port when that
                  doesn't answer (carried by telepy) (~/.ssh/telepy.conf)
✓ right now       the SSH port telepy.example.com:24242 (the web port only
                  when it doesn't answer)
```

On the web port the SSH hop sends a keepalive every 30 s, so a proxy in front of it (a CDN, a load balancer) doesn't close an idle session.

On the web port (and to an HTTP proxy's CONNECT) `telepy` sends an ordinary desktop Chrome User-Agent, so a proxy that only reads that header lets it through like a browser. Set `TELEPY_USER_AGENT` to send another string; `%20` and the like are decoded. The TLS handshake stays `telepy`'s own, so a service that fingerprints it still knows.

To keep to one port, for a network where you know which one works or to try the other one on purpose:

```sh
telepy ssh box --via ssh                   # only Telepy's SSH port
telepy ssh box --via web                   # only its web port
```

`TELEPY_SSH_VIA` does the same for every command. With one port picked, telepy fails with the reason when that port can't be reached instead of trying the other. On the SSH port Telepy may record the address of whatever sits in front of it (OrbStack's or Docker's port forwarding, a NAT) rather than yours; `--via web` is the way to have your real address in the sign-in history.

Older versions asked before using the SSH port (`--fallback`, `telepy config fallback`). That question is gone. The flag is still accepted and does nothing, and blocks those versions wrote keep working without asking.

### Your `~/.ssh/config`

To put your devices into your own ssh config:

```sh
telepy config install box nas              # these two; kept in ~/.ssh/telepy.d/, a file telepy writes whole
telepy config install --all                # every tunnel you can use, new ones included once config update runs
telepy config update                       # bring the file up to date: new, renamed and deleted tunnels, changed accounts and keys
telepy config update --check               # report only; exit 1 when something would change (a login script, a cron job)
telepy config remove nas                   # take one out of your ssh config (the tunnel stays); update leaves it out from then on
telepy config install --all --file ~/.ssh/config   # into one file only, the way it worked before (update leaves it alone)
```

Leave the tunnels out of `config install` or `config remove` in a terminal and telepy lists them to tick: Space ticks a tunnel, Ctrl+A ticks everything that matches what you typed, and Enter goes ahead with the ticked ones. With nothing ticked, Enter does nothing: the highlighted row is never taken for an answer. `install` lists the tunnels you can use, with those already installed at the end and out of reach; `remove` lists what the file holds, each with its host names. The full command is printed afterwards (`→ telepy config remove nas cam`). In a pipe, with `--plain` or in CI nothing is asked, and leaving the tunnels out is the error it always was.

Each server you sign in to gets its own file in `~/.ssh/telepy.d/`, and `~/.ssh/config` gets one `Include telepy.d/*.conf` at the very top, added once. ssh keeps the first value it reads, so your own `Host *` defaults further down can't override Telepy's host-key pinning or keepalive. The file starts with a few lines saying whose it is and what it holds, and telepy rewrites it whole, so a renamed tunnel simply changes its name and a deleted one is gone. A host only goes when the file is yours on that server, nobody has edited it, and your sign-in isn't limited to some tunnels: with a limit, telepy can't tell a deleted tunnel from one it isn't allowed to see, so it won't keep a file at all. Hand edits are noticed and left alone (in a terminal it offers to replace the file and keeps yours as a backup); your own settings belong in `~/.ssh/config`. Host keys go to `~/.ssh/telepy_known_hosts`, and the keys ssh learned on first contact stay there. Every file it changes or removes is backed up first into the `backups` folder of telepy's settings (`~/.config/telepy/backups`), where no `Include` can reach it. `telepy doctor` says when the file is behind Telepy's tunnel list.

Hosts from the web's SSH config dialog or an earlier telepy live in `~/.ssh/telepy.conf`. When `install` or `update` finds this server's hosts there, it asks: replace them with the new file, delete them all, or keep them. Kept hosts keep their names to themselves, because ssh merges two hosts of the same name line by line, which helps nobody. Without a terminal nothing is asked and nothing moves; `--take-over` replaces them from a script. Like the web dialog, it leaves alone same-named devices that belong to another Telepy server. To have both, give this server's names a prefix: **Add a prefix**, beside the device names in the web's SSH config dialog.

A host name telepy writes is a word on your computer from then on. When one of them also means something else there (ssh reads it as an IP address, it is `localhost`, or the server's administrators list it as a name that means something else), `install` and `update` say so on stderr, also with `--print` and `--check`, and `update --json` lists it under `also`. The way out is a name prefix for this server, set in the web's SSH config dialog; `telepy config update` then writes the new names and drops the old ones from its file. More in [Tunnel names](device-connections-identity.md).

A host of your own that goes through a name telepy takes away is left as it is; a LAN host pasted from the web's Network page is one, with its `ProxyJump <device>` line. `install`, `update` and `remove` name each of them on stderr, also with `--print` and `--check`, and `update --json` lists them under `left_jumping` (`host` and `through`). telepy reads `ProxyJump` lines and the plain `ProxyCommand ssh -W %h:%p <name>`; any other `ProxyCommand` is a shell command and is not read. Point the host at a name that exists. A machine on the device's network needs no block at all: `telepy ssh <tunnel>/<host>`.

`config tidy` simplifies the config you already have:

```sh
telepy config tidy                         # simplify ~/.ssh/config: shows what changes + the diff, asks, keeps config.bak
telepy config tidy --check                 # report only; exit 1 when it could be simpler or has lines worth a look (dotfiles CI)
```

It needs no sign-in and never sends the file anywhere. It follows the rules of the web's **SSH config editor** (same engine, kept identical by shared test cases):

- Lines that several hosts share are written once, in a `Host a b c` block after them. A host that sets its own value keeps it.
- `HostName web1.example.com` under `Host web1` becomes `HostName %h.example.com`.
- Repeats that ssh never reads are dropped.

Every name in the file is then resolved again and must read exactly as before. Nothing is moved across `Match` or `Include`, and Telepy's own blocks keep their markers. It also lists lines that never take effect and options ssh doesn't know.

`--wildcards` allows `Host web-*` where no other name in the file would match. `--yes` writes without asking (a backup is still made). `--file <path>` simplifies another file.

### VS Code and VSCodium

Remote development in an editor is plain ssh underneath. VS Code's **Remote - SSH** and VSCodium's **Open Remote - SSH** (from Open VSX) read `~/.ssh/config` and list every `Host` in it, so after `config install` your devices are simply there. Pick one and the editor sets up its server on the device like on any other machine; it never needs to know Telepy is in between.

```sh
telepy config install --all                # the SSH port, and the web port when it doesn't answer (no python3)
telepy config install --all --via web      # only the web port
telepy config install --all --via ssh      # only the SSH port
```

The default suits a laptop that moves between networks: at home it uses the SSH port as plain ssh would, and on a network that only lets HTTPS out it takes the web port without asking, with one line in the editor's log saying why. An editor never has a question to answer, which matters because it has no terminal to answer it in.

The block for Telepy runs `telepy _carrier`, the same carrier `telepy ssh` uses. It names plain `telepy` when that is the one on your PATH, so one config can serve several computers. When tunnels come and go, `telepy config update` brings the file up to date, the block for Telepy included.

The device has to run the editor's server: Linux with glibc (x64, arm64, armhf), macOS or Windows. Routers on OpenWrt and other musl systems usually can't, though `telepy ssh` and the web terminal still work there. A device without internet access can take the server from your computer (VS Code's `remote.SSH.localServerDownload`).

### Run commands

```sh
telepy exec box -- systemctl is-active nginx
telepy exec --label env=prod -- uptime     # every tunnel with the label, in parallel, "name | " prefixes
telepy exec --group Lab -u root --timeout 300 -- apt-get -y upgrade   # a tunnel group of yours, one account, timeout ≤ 600 s
telepy exec box nas --json -- df -h /
telepy exec box --wait-approval -- sudo reboot   # keep waiting while a command rule holds it for approval
```

`exec` opens a short-lived session per tunnel through Telepy, runs the command and closes the session (`POST /api/ai/sessions`, then `POST /api/ai/sessions/{id}/exec`). These sessions are treated like an MCP agent's: the same cleanup, command rules and audit. The timeout is 60 s unless you say otherwise. Ctrl+C closes the sessions too and exits 130; a command that had already started may still finish on its device. A person may hold only so many of these sessions at once (the site setting **AI Sessions per User**, 3 by default), so with more targets than that the rest wait their turn: the command still runs everywhere, a few devices at a time. Sessions that something else of yours holds (an MCP agent, another `exec`) count too; when they fill every slot, the targets fail with the limit in the message.

The commands show up on the **AI activity** page under the token's name, or under the CLI's app name after a browser sign-in.

### Copy files

```sh
telepy cp box@pi:/var/log/syslog ./syslog
telepy cp ./config.yml box@pi:/etc/app/
telepy cp box/admin@nas:/srv/backup/db.tgz .   # a machine behind the device
```

`cp` copies over SFTP through Telepy's API and needs the `ssh:files` scope. To reach a machine behind the device, write it after a slash: `<tunnel>[@account]/[login@]<host>:<path>`, the host by its label, address or id from `lan ls`. The device's sshd opens the hop and Telepy logs in there with its key; set `TELEPY_LAN_PASSWORD` to log in with a password instead (it's used once and never stored). Nothing is installed on either machine. `scp` is the OpenSSH way and needs your personal SSH key.

When the device side is a folder, or a link to one (`/tmp` on a Mac), the file goes into it under its own name.

A download is written straight to disk (a device folder arrives as one zip), into a temporary file next to the target that takes its name once everything has arrived. If the network drops or you press Ctrl+C, the file you already had is still there. (If that folder doesn't let you add files, or the file belongs to someone else, it is written into directly.) An upload goes in 8 MiB parts, so a proxy in front of Telepy with a request size limit (Cloudflare allows 100 MB) doesn't stop a big file, and a part that drops is sent again. Ctrl+C removes the unfinished upload from the device.

On a terminal a copy shows its progress, and says `cp` in front of it. A folder is zipped while it is on its way, so nobody knows how large the zip will be; the percent goes by how much of the folder Telepy has read, and the size next to it is what has arrived.

### Sessions, recordings and snippets

```sh
telepy sessions                            # live sessions on your tunnels
telepy sessions end 42
telepy recordings ls --tunnel box
telepy recordings play 17 --speed 2        # with its timing, pauses capped at 2 s (--idle-limit 0 keeps every pause)
telepy snippets ls --tunnel box
telepy run "restart service" box --var svc=nginx   # -y skips the "ask first" confirmation
```

Ending a session is not a revoke: the person can reconnect.

### LAN hosts

```sh
telepy lan ls box                          # the LAN hosts Telepy knows behind a device
telepy lan map box                         # the device's networks as a map of addresses (# host, G gateway, D the device, x not seen, . free)
telepy lan add box 192.168.1.20 --label nas --user pi --port 22
telepy lan rm box nas                      # by id, address or label
telepy lan scan box                        # scan its network (network:scan), wait, list with WHAT and NOTE columns
telepy lan show box 192.168.1.20           # what each port showed: page title, server, certificate, banner
telepy lan check box 192.168.1.20          # probe just that machine again now (network:scan)
telepy lan schedule box --every 6h         # rescan as you while the device is online (1h, 6h, 12h, 1d, 1w; off stops)
telepy lan watch box 192.168.1.20          # be told when a scan finds it gone, back or with other ports
telepy lan wake box 192.168.1.20           # send a Wake-on-LAN packet from the device (ssh:exec; needs the MAC from a scan)
telepy lan os box 192.168.1.20             # which OS it runs: ping TTL, SSH greeting, SMB name, nmap -O when the device can (network:scan)
telepy lan edit box nas --labels rack-2,prod --note "top shelf"   # labels and a note (tunnels:manage)
```

Listing and `show` need `tunnels:read`; `scan` needs `network:scan`. Adding and removing need `tunnels:manage`, which only API tokens can carry.

**A shell on one of them**: `telepy ssh <tunnel>/<host>` goes through the device to a machine behind it, with the system's ssh. The host is its label or its address from `telepy lan ls`; a login and a port can be written (`box/admin@nas:2222`), else the ones saved for the host are used, else ssh's own default login and port 22. `telepy ssh box/` in a terminal lists the hosts to pick from, and there `lan ls` and `lan scan` end with a command to copy when they saw SSH on one. You sign in to that machine yourself, with your own key or the password ssh asks for: Telepy's key stays on the server, so this is not the login the web terminal and `telepy cp box/nas:…` use. `-i` is the key for the hops to Telepy and the device; a key just for the machine goes in `--ssh-opt "-i ~/.ssh/nas_key"`, and `--ssh-opt` as a whole belongs to that last hop, as do `-L`, `-R` and `-D`; it can add options but not change where the connection goes. Keys your ssh agent holds are offered to the machine as with any ssh. The connection `telepy ssh` keeps between shells is not used here. Its host key is remembered per Telepy server and tunnel in `~/.ssh/telepy/lan/`, not in `~/.ssh/known_hosts`: 192.168.1.20 at home and at the office are two machines. A name telepy does not know is an error, never a DNS lookup: write the address, or give the host a label with `telepy lan add`. The device's sshd has to allow forwarding (`AllowTcpForwarding`), and behind a Mac a host has to be written as an address.

By default a scan sends one `GET /` to every open web port (HTTPS ones also show their certificate) so it can tell a router from a NAS or a Proxmox host; those machines log it as an ordinary browser visit from the device (desktop Chrome, unless an admin sets another user agent under Site settings → Devices & network). Every other port is only listened to. `--no-identify` turns the GET off.

A scan also lists what the device itself listens on (one row, address `localhost`: services that only answer on the device's own loopback open from there too, and the silent ones get the same single `GET /`), marks the device's default gateway, and compares the result with the scan before. `lan scan` ends with a line such as `Since the previous scan: 1 new (192.168.1.40); 1 not seen (192.168.1.33); ports changed on 1 (192.168.1.20 +443 -80).`, and the table's NOTE column says `this device`, `gateway`, `new`, `+443 -80` or `not seen`. Only machines in the scanned networks are compared, and ports only where this scan probed them, so a shorter `--ports` list doesn't count as ports closing. `lan ls` starts with when the last scan ran, which networks and the gateway.

A **scheduled rescan** (`lan schedule`, or Repeat in the web app's scan dialog) runs the same scan as whoever set it, while the device is online; it stops by itself when that person loses owner / ADMIN. After a scan of the whole network, addresses the list didn't have are told to the owner and ADMIN sharees (not on a network's first scan). A **watched** host (`lan watch`, the bell in the web app) tells you when a scan or `lan check` finds it gone, back, or with ports opened or closed. Both are in-app notifications, desktop notifications, pushes and the webhook events `lan.new_hosts` / `lan.watched_host`, following your notification preferences. A scan of a single address, like `lan check`, tries every port on it instead of only the lowest one.

**Waking a machine**: a Wake-on-LAN packet only travels inside the device's own network, so `lan wake` (or Wake in the web app's host panel) has the device send it: it tries `wakeonlan`, `etherwake` / `ether-wake` (also with `sudo -n`) and `python3`, or PowerShell on a Windows device, and broadcasts to the host's network on UDP 9. The machine needs Wake-on-LAN turned on and its MAC address known (a scan reads it from the device's neighbour table while the machine is on). Anyone who can see the tunnel and has an account they may use there can wake its machines; each wake goes into the tunnel's Logs. **Labels and notes** (`lan edit`, or the host panel's Details tab) are yours to write; scans never change them, and the web app's search finds them (`label:rack-2`, or any word of a note).

### Port forwarding

```sh
telepy forward box 192.168.1.20:8080 --open   # a LAN web page: forwards the port to localhost, then opens your browser
telepy forward box@pi nas --open              # a host from `telepy lan ls`, by label; its first web port
telepy forward box localhost:3000 -l 13000    # the device's own port 3000 on localhost:13000
telepy ssh box -N -L 8080:localhost:80 -L 15432:localhost:5432   # several ports at once
telepy ssh box -N -D 1080                     # a SOCKS proxy: every address as the device sees it
telepy ssh box -N -R 9000:localhost:3000      # the other way: the device's localhost:9000 reaches your port 3000
```

| You want | Use | The connection goes |
| --- | --- | --- |
| One port of the device, or of a machine behind it | `telepy forward` | your computer → device → host |
| Several ports, or a shell as well | `telepy ssh -L` (`-N` = no shell) | your computer → device → host |
| Every address as the device sees it | `telepy ssh -D`, then your browser's SOCKS proxy | your computer → device → anywhere |
| The device calling something on your computer | `telepy ssh -R` | device → your computer |

`-L`, `-R` and `-D` take what ssh takes; Telepy only adds the route through the tunnel. With `-L`, `-D` and `forward` the device makes the connection to the host, so only the device has to reach it. `-R` listens on the device's localhost unless its sshd allows more (`GatewayPorts`). `telepy examples forward` prints these in the terminal, and the web's Command sheet builds them with your own ports.

`forward` writes the same ssh config as `telepy ssh`, runs `ssh -N -L 127.0.0.1:<local>:<host>:<port>` through the device, waits until the local port answers, prints the address and keeps forwarding until Ctrl+C. The local port is the same number (plus 10000 below 1024) or the next free one; `--local` picks it. Only this computer can use it: it listens on 127.0.0.1. It needs `tunnels:read` and your personal SSH key, like `telepy ssh`. In the web app, the Network page opens the same pages in Telepy's remote browser instead.

### The Commands page on the web

Everything above is also on the **Commands** page of the web interface, filled in with your own tunnel and account, so a line can be copied as it is. It is one page. The list on the left has a row per feature (port forwarding, VPN, files, many devices…), and the right side shows one thing at a time. Everything on it runs with the telepy CLI; an item that plain ssh can do too carries a green `ssh` mark (with its flag, such as `ssh -L`). Pick an ssh way under **Run with** and the items that need telepy fade and carry the `>_` icon instead.

![The Commands page: the features on the left, one example on the right with its command, what each part is and what a run prints](images/en/sheet-topic.png)

- **Fill-in tasks** (port forwarding, a VPN for all traffic or for one network, hopping to another machine, copying files) come first under their feature: fill in the blanks and the command follows. Point at any part of the command to read what it does; the blanks it uses light up, and a blank you are editing lights its part of the command. Under it is what a run looks like, with your own numbers. A command that prints nothing when it works (`ssh -N`) says so.

![A task on the Commands page: the command explained part by part, and what a run looks like](images/en/sheet-task.png)

- **Examples** are the CLI's own, one card each. The command comes first, each part underlined in its own colour, and a line under it says in a few words what every part is. Then comes what a run prints. The output is from real runs, and the names in it are examples. A command with nothing to print (a shell on the device, a sign-in that continues in the browser, a VPN that needs admin rights first) says what happens instead.
- **Search** (`/`) reads every task and example, in English, 中文 or 日本語.
- **telepy CLI: install and reference** is the first group of the list. It is the guide to the CLI itself, on the same page: install and sign in (three steps, with the install command for this computer), every command, and troubleshooting. While your account has no telepy sign-in yet, a card whose command needs telepy says so, with a button that opens the install steps. Old links to the CLI page land here.
- **telepy or ssh?** compares the tools that overlap: `forward`, `ssh`, `proxy` and `vpn` for ports and networks, `cp`, `scp`, `rsync` and `sftp` for files, `ssh`, `exec` and `run` for commands. It shows what each can do, what each needs, and which one covers another.

![Ports and networks: what forward, ssh, proxy and vpn can each do](images/en/sheet-tools.png)

The same samples are in the terminal: `telepy examples everyday --output`.
