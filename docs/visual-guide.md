# Telepy in pictures

<p align="center"><b>English</b> | <a href="./visual-guide.zh-TW.md">繁體中文</a> | <a href="./visual-guide.ja.md">日本語</a></p>

Most pages in Telepy have an info button. It opens a diagram of what is going on: which path a connection takes, which layer made a decision, where something stopped.

This page collects those diagrams, plus a few screen recordings, so you can see how the parts fit together before you open the app. Each picture says where its button lives and links to the document with the details.

The pictures come from a demo server full of made-up devices ([how the screenshots are made](./screenshots/README.md)). In the app the diagrams are live and show your own devices, accounts and settings.

**Contents:** [Adding and removing devices](#adding-and-removing-devices) · [Working on a device](#working-on-a-device) · [Sharing and control](#sharing-and-control) · [Keys and SSH configs](#keys-and-ssh-configs) · [Notifications](#notifications) · [Automation](#automation) · [Signing in](#signing-in) · [Running the server](#running-the-server)

## Adding and removing devices

### Why a reverse tunnel

Find it: **Tunnels → Create Tunnel**, the diagram at the top.

It plays a short story in three parts. The device sits in a private network whose router drops every connection from outside. So the device dials out to Telepy, and you come in through the line it opened.

![The create page's network scene: without Telepy, the device dials out, you come in through the tunnel](images/en/setup-story.gif)

No port is opened on the router, so the network stays as isolated as it was, and whoever looks after that router can keep sleeping. Only people you allow in Telepy get through.

### One command, followed live

Find it: **Create Tunnel → One command → Create the command**.

Paste the line on the device and the page lights up each step of the script as it happens: what the device has, host keys, the gateway check, registration, authorizing Telepy, the service. It is done once Telepy has logged in through the tunnel. The whole script is explained in [One-command device join](./device-join.md).

![A device running the one command; the page follows each step until Telepy has logged in](images/en/join-live.gif)

### Device facts

Find it: a tunnel's page → **Device → How these are collected**.

Once a day Telepy logs in to each connected device with a read-only script and reads the OS, uptime, memory, disk, load and whether a reboot is pending. The dialog shows the path, the last and next run, the exact commands, and the thresholds behind each warning.

![How device facts are collected: Telepy's daily read-only login and the commands it runs](images/en/device-facts.png)

### Deleting a tunnel

Find it: a tunnel's menu → **Delete tunnel**.

Before anything happens, the dialog maps who reaches the tunnel and what sits on the device: the tunnel service, the keys Telepy installed for each account, and the service key. Each choice shows its outcome right on the map.

![The delete dialog's impact map and the steps Telepy will take](images/en/delete-impact.png)

Then it runs step by step, live. Telepy cleans the device while the tunnel is still up, waits for the device to drop by itself, makes sure it stays down (the tunnel version of checking the stove twice), and only then deletes the tunnel.

![Deleting a tunnel: each step lights up live until the report](images/en/delete-live.gif)

## Working on a device

### Terminal

Find it: **Terminal page → How it works**, in the header.

Your browser ─ Telepy ─ the device's shell, with the round trip of each hop. When a connection fails, the diagram shows where it stopped. Background reading: [How the backend reaches devices](./device-connections.md) and the [Latency deep dive](./latency-deep-dive.md).

![The terminal's path: browser, Telepy, the device's sshd, with round trips](images/en/terminal-flow.png)

### Shells that survive a dropped connection

Find it: **Preferences → Terminal → How it works**, next to the setting that keeps shells after a drop.

The timeline runs connected ─ drop ─ kept for N ─ reattach, or time's up. It also shows which layer decides how long: your setting, the site's ceiling or the tunnel's policy.

![When the connection drops: how long the shell is kept and who decides](images/en/detach-timeline.png)

### Files

Find it: the file manager's **How files work here** button.

Everything you do in the file manager goes through one shared SFTP channel, on the same login as your terminal. The dialog also shows where things stop when the device is offline or Telepy is waiting for you to confirm it's you.

Downloads land in your browser's own download list. A folder (or several picked items) comes as one zip that Telepy packs while it sends, so nothing waits for the whole folder first; a file Telepy can't read is listed in `TELEPY-SKIPPED.txt` inside the zip. Uploads go in 8 MiB parts, so a big file or a dropped folder gets past a proxy's size limit, and a part that drops is simply sent again. The file only appears on the device once every part is there. If an upload stops part-way (a closed tab, a lost connection), upload the same file again and it carries on where it stopped; Telepy first checks the end of the device's copy against your file, so a changed copy or a different file starts over instead. Unfinished uploads are listed in that folder with Continue and Discard, and Telepy removes them from the device 24 hours after their last activity. Downloads and big uploads open an SFTP channel of their own next to the shared one, so browsing stays quick while they run, and a slow device link doesn't make them time out.

![How files reach the device: one shared SFTP channel through the tunnel](images/en/file-flow.png)

### Toolbox

Find it: **Toolbox → How the toolbox works**.

A snippet's variables are filled in your browser, then the snippet is typed into your shell line by line. So command rules see every line, exactly as if you had typed it yourself.

![How the toolbox works: snippet, variables, your shell, command rules, device](images/en/toolbox-flow.png)

### Remote desktop

Find it: **Remote desktop → How it works**, while connected.

The top is the path: browser ─ Telepy ─ device ─ desktop, with round trips. Below it is everything that travels on the connection (picture, input, clipboard, sound, files), each with its state and the reason for it.

![The remote desktop's live path and the streams on the connection](images/en/desktop-flow.png)

Find it: **Remote desktop → Ways to connect**.

This one puts RDP / VNC through guacd next to RustDesk decoded in the browser: where the picture is drawn, which layers encrypt what, and how to choose. All the details are in [Remote desktop](./remote-desktop.md).

![Two ways to connect a remote desktop, side by side](images/en/desktop-ways.png)

### Remote browser

Find it: **Remote browser → Start Browser**.

Starting shows three steps: a proxy through the device, a fresh Chromium in Telepy's browser container, and the picture in this tab. Then the browser appears, and its traffic leaves through the device. More in [Remote browser](./remote-browser.md).

![Starting a remote browser step by step](images/en/browser-start.gif)

## Sharing and control

### Login accounts on a device

Find it: a tunnel's menu → **Target Server Users → What are these accounts for?**

The chain is Telepy users ─ the allow-list ─ OS accounts ─ the device's sshd. The device can't tell Telepy users apart, so the allow-list is the real boundary.

![Who may log in as which account, and why the allow-list is the boundary](images/en/target-users.png)

An account name is whatever the device calls the account, and it is copied as is into the SSH config of everyone who uses the tunnel. So Telepy refuses a name with a line break or with characters that mean something to ssh or the shell (`'`, `"`, `;`, `|`, `%` and their friends), which is the same check OpenSSH applies to user names. Names with a space or a domain, such as `John Doe` or `CORP\alice`, are fine. A name added before this rule that breaks it is marked **Can't be used** and stays out of generated configs and scripts until you remove it and add the account under its real name.

### Feature permissions

Find it: **Admin → Users & access → Feature permissions → How it works**.

There are two independent gates, and both apply. One decides which tools a person may use: default → everyone → roles → the person, who has the last word. The other is sharing, which decides which tunnels they reach.

![Feature permissions vs sharing: two gates, both apply](images/en/access-lanes.png)

### How a command is decided

Find it: **Command rules → How a command is decided**.

A command is first split up, looking through sudo, `sh -c` and pipes. The pieces are checked against the site-wide and personal rules in force on the tunnel, and the verdict is run, remind, approve or block. The path of the last command you tried lights up. More in [Command rules in the MCP guide](./mcp.md#command-rules-ssh_exec).

![How a command is decided: split, site-wide rules, personal rules, verdict](images/en/command-decision.png)

### Watching a terminal

Find it: **Live sessions → How watching works**.

Their browser ─ Telepy ─ device, with your browser branching off Telepy. You see their screen and they are told you are watching. You can type only once they hand you the keyboard.

![Watching someone's terminal and asking for control](images/en/watch-flow.png)

### Who changed what

Find it: a tunnel's page → **Logs**. For the whole site: **Admin → Audit log**.

Every change leaves a line: who made it, and whether in the browser, with an API token, an app or the `telepy` command line. A tunnel's log covers the tunnel itself (made, renamed, deleted), its login accounts, the LAN hosts behind it, its settings, its keys and who it's shared with, next to its connections and sessions. Pressing Save without changing anything leaves nothing.

What a person did, and what others did to their session or their access, is there for that person, the tunnel's owner, its ADMIN sharees and administrators to read. Anyone else the tunnel is shared with isn't told who opened a terminal, what was changed or who else it's shared with. What the device did (it came online, went offline or stopped answering) is for everyone the tunnel is shared with, except that a line with the device's IP address is only for those who manage the tunnel or have a login account there. A line about the LAN behind it needs **LAN discovery**, for the owner too. A deleted tunnel's log stays, but from then on only administrators can open it, in the Audit log.

![A tunnel's log: who changed what, and by which way in](images/en/tunnel-log.png)

## Keys and SSH configs

### Device key lists

Find it: **Keys → How it works**.

Your key → the device's key list → the accounts you may use there (and picked) → each account's `authorized_keys`. Telepy only removes keys it added itself, and if you lose access, your keys come off again.

A tunnel's **Logs** say who put which key on the device's list and for which accounts, who took one off, and who removed keys from a file on the device by hand. A key that came through a key group is marked as such. A line like that is for whoever made the change, the tunnel's owner, its ADMIN sharees and administrators: nobody else is shown other people's keys.

![Where your public key goes: list, allowed accounts, authorized_keys](images/en/key-placement.png)

Find it: **Keys → Key groups → How key groups work**.

Give a group of keys once, to devices and tunnel groups — tick as many as you need in one go (**Give to…**). It stays in step as you add keys or tunnels later.

![A key group granted to a tunnel group and the devices it reaches](images/en/key-groups.png)

### Connecting from your computer

Find it: Tunnels → **Connect to devices**, or a tunnel's page → **Connect to it**.

There are three ways from your computer to a device: the `telepy` command line, plain `ssh` with a `Host` block in `~/.ssh/config`, and the browser. The dialog lists what each one needs. A tunnel's **Connect to it** tab then gives the one command for that device, plus a checklist of what is still missing: your key, the device being online, your key on the device, and either `telepy` or the config block. That tab is about you reaching the device. How the device itself dials in to Telepy is the next tab, **Device to Telepy**.

![The three ways from your computer to a device: telepy CLI, ssh with ~/.ssh/config, the browser](images/en/connect-ways.png)

### SSH config for your computer

Find it: a tunnel's menu → **SSH config**.

Your computer ─ ssh ─ Telepy ═ tunnel ═ device. The dialog explains what the generated `Host` entry does and how your key gets in. After that it's just `ssh <alias>`.

![The SSH config dialog: route map, the Host entry and its steps](images/en/config-route.png)

Find it: **SSH config → About these ways**, next to "Reach Telepy via".

Your computer reaches Telepy either on the SSH port or through the web port. That choice is separate from how the device dials in. More in [How the backend reaches devices](./device-connections-gateway.md#laptops-on-the-web-port).

![How your computer reaches Telepy, next to how the device connects](images/en/transport-info.png)

### SSH config editor

Find it: **SSH config editor → How it works**.

Pick a name and follow how ssh reads the file for it, before and after the simplification: the first value wins, some options add up, and you see what each wildcard matches. In a terminal, `telepy config tidy` does the same ([CLI](./cli-commands.md)).

![How the simplified config reads the same for every name](images/en/tidy-info.png)

## Notifications

### In-app and desktop notifications

Find it: **Preferences → Notifications → How it works**.

Event ─ site default ─ your default ─ this tunnel ─ result. It shows which layer decides whether a toast or desktop notification appears, and where an admin has enforced it.

![How a notification is decided: site default, your default, this tunnel](images/en/notify-flow.png)

### Opting a tunnel out of a site-wide webhook

Find it: **Webhooks → Site-wide webhooks → How opt-outs work**.

Pick a webhook and a tunnel to see whether that tunnel's events reach the admins' channel, and who opted it out. More in [Webhooks](./webhooks.md).

![Where a tunnel's events go: event, site-wide webhook, opt-out, channel](images/en/webhook-optout.png)

## Automation

### Four ways in

Find it: **API → Four ways in**.

Web sign-in, API token, CLI sign-in and MCP app are four separate lanes into Telepy. Flip "What if I…" and you'll see that revoking one cuts only its own lane. More in [CLI and API tokens](./cli-tokens.md#four-ways-in-four-keys).

![Four ways in: revoking one lane leaves the others working](images/en/ways-in.gif)

### The `telepy` command line

Find it: **CLI → How it works**.

Most commands go over HTTPS with your sign-in. `ssh`, `scp` and `sftp` are different: they use your system's OpenSSH with your personal key, through the gateway.

![How the CLI reaches your devices: the REST lane and the OpenSSH lane](images/en/cli-flow.png)

### MCP apps

Find it: **MCP → What can an app reach?**

App ─ Telepy ─ device ─ LAN / internet, lit up by the scopes of a connected app. What it may change in Telepy itself, such as who uses a tunnel, has branches of its own. More in [MCP](./mcp.md).

![What an MCP app can reach, by scope](images/en/agent-reach.png)

## Signing in

### Staying signed in

Find it: **Preferences → Security → How staying signed in works**.

A sign-in renews itself while you use Telepy and ends after a stretch of not using it. Signing a browser out from somewhere else cuts it off at once.

![How a web sign-in renews and ends](images/en/session-life.png)

### The discreet sign-in page

Find it: **Site settings → Sign-in → Sign-in page look → Discreet**.

Only the word "Telepy", a moving background and the lines you write, typed out one by one. Made for a server that would rather not introduce itself.

![The discreet sign-in page: the word Telepy, a moving field and typed lines](images/en/discreet-signin.gif)

### The Tapi sign-in page

Find it: **Site settings → Sign-in → Sign-in page look → Tapi**, for any of the four pages.

Tapi keeps you company on every page, in a scene that fits the job. On the sign-in page it is a cup of bubble tea with pearls rising. On the app connection page, paper planes bring the app's request and Tapi holds the letter. The CLI pages are a terminal, prompt line included. The approval page is a counter on grid paper, where Tapi wears sunglasses and stamps your approval.

Tapi reacts as you go. It watches you type your username, turns around while you type the password, and is visibly startled if you show the password anyway. At the counter it warns you when you tick a permission that can change things on your devices. Approve and a big OK stamp lands; deny and it waves the app goodbye. Click the background for a small surprise; poke Tapi and it giggles.

![The Tapi look on the four pages: bubble tea, paper planes, a terminal and the approval counter](images/en/tapi-pages.png)

### Helping someone back in

Find it: **Admin → Users & access → Users → Manage → Security → Password → How resets work**.

Two lanes with the same four stops, so they line up: a reset link (the person chooses the password and keeps two-step sign-in) and a temporary password (you choose it, two-step sign-in is removed and set up again, and it works for 7 days). The lane this person is on lights up to the stop they have reached. The table below says which one fits.

![How resets work: the reset link and the temporary password side by side, and which one to use](images/en/accounts-reset-info.png)

The whole story, from creating accounts to sign-ups that wait for approval, is in [**Accounts and passwords**](./accounts.md).

## Running the server

### Server health

Find it: **Admin → Server health → How it works**.

Visitor ─ proxy ─ Telepy backend ─ data on disk, with the companion services alongside. Each part is lit by its checks, and "Right now" names the first one that needs attention.

![Server health: the parts of a Telepy server and their checks](images/en/health-flow.png)

Find it: **Server health → Visitor addresses → How Telepy sees your address**.

It walks the X-Forwarded-For chain of your own request, hop by hop. When proxies hide the real address, it tells you what to fix.

![How Telepy works out a visitor's address, hop by hop](images/en/client-ip.png)

### `.env` and Site settings

Find it: **Site settings → Server → How .env and this page combine**.

For every setting that can also come from `.env`: `.env` wins and locks the field; otherwise the saved setting applies; otherwise the built-in default.

![Where each server setting comes from: .env, this page or the default](images/en/setting-source.png)

Find it: **Site settings → Server → SSH host → Why two names?**

When the web name goes through a proxy that only carries web traffic, SSH needs a name of its own that points straight at the server.

![Why SSH can need its own name: the web lane and the SSH lane](images/en/ssh-host.png)
