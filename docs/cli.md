# The `telepy` command line and personal API tokens

<p align="center"><b>English</b> | <a href="./cli.zh-TW.md">繁體中文</a> | <a href="./cli.ja.md">日本語</a></p>

`telepy` is Telepy in your terminal. It lists your tunnels, takes `ssh`, `scp` and `sftp` straight to a device, runs a command on one device or on every device with a label, copies files, shows and ends live sessions, plays terminal recordings and runs toolbox snippets. It's for anyone who finds opening a web page a lot of ceremony for one `uptime`.

Scripts and CI use the same commands. Instead of a browser sign-in, they carry a **personal API token**.

Tokens and CLI sign-ins live on the **API** page in the web (sidebar **Integrations → API**), which has four tabs:

- **CLI sign-ins**: every computer you ran `telepy login` on.
- **Your tokens**: create, check and revoke tokens.
- **What a token can call**: every endpoint, with a copy-ready `curl` and the matching `telepy` command.
- **Activity**: what your tokens and CLI sign-ins did.

## Install

The easy way is the **Commands** page in the web (sidebar **Commands**): the first group of its list, **telepy CLI: install and reference**, picks the install command for your computer from your browser, gives you the sign-in command for your server, and lists every command. The examples are on the same page, filled in with your own tunnels, accounts, labels, groups and snippets; `telepy examples` shows the same ones in the terminal.

By hand, it goes like this. Every Telepy release from `v2.8.0` on carries the CLI for:

- macOS arm64 and x86_64
- Linux x86_64 and arm64 (static, musl)
- Windows x86_64

Each build comes from that release's tag and reports the same version (`telepy --version`). The file names carry no version, so `releases/latest/download/…` always gets the newest.

```sh
# macOS / Linux
TARGET=aarch64-apple-darwin   # x86_64-apple-darwin, x86_64-unknown-linux-musl, aarch64-unknown-linux-musl
curl -fsSL "https://github.com/NatLee/telepy/releases/latest/download/telepy-$TARGET.tar.gz" | tar xz telepy
sudo mkdir -p /usr/local/bin && sudo install -m 755 telepy /usr/local/bin/ && rm telepy
telepy --version
```

```powershell
# Windows: unpacks into %LOCALAPPDATA%\telepy and adds it to your PATH once
$dir = "$env:LOCALAPPDATA\telepy"
Invoke-WebRequest https://github.com/NatLee/telepy/releases/latest/download/telepy-x86_64-pc-windows-msvc.zip -OutFile "$env:TEMP\telepy.zip"
Expand-Archive "$env:TEMP\telepy.zip" $dir -Force
$p = [Environment]::GetEnvironmentVariable("Path", "User")
if (($p -split ";") -notcontains $dir) { [Environment]::SetEnvironmentVariable("Path", "$p;$dir", "User") }
$env:Path += ";$dir"
telepy --version
```

For a specific version, use `…/releases/download/v2.11.0/telepy-$TARGET.tar.gz` instead.

`ssh`, `scp` and `sftp` also need the system's OpenSSH client on your PATH. `telepy doctor` checks that for you.

### Check what you downloaded

Each archive has a `.sha256` next to it, and every release has a `SHA256SUMS`: `curl -fsSL …/telepy-$TARGET.tar.gz.sha256 | sha256sum -c` (on macOS, `shasum -a 256 -c`).

The binary carries no Apple or Microsoft signature. If you downloaded it with a browser instead of `curl`, macOS wants `xattr -d com.apple.quarantine telepy` before it will run it.

Two more checks prove that a release file really is Telepy's. Neither needs an account.

- **Build provenance**: every file of a release is attested by the build itself (GitHub artifact attestations). `gh attestation verify telepy-$TARGET.tar.gz --repo NatLee/telepy` names the commit and the workflow run that produced exactly these bytes.
- **The signed checksum list**: `SHA256SUMS` is signed with Telepy's release key, an OpenSSH ed25519 key whose public half is in [`src/backend-api/src/release_key.rs`](../src/backend-api/src/release_key.rs). The signature is `SHA256SUMS.sig`, in OpenSSH's signature format, so OpenSSH alone can check it:

  ```sh
  echo "telepy-release $(sed -n 's/^ *"\(ssh-ed25519 [^"]*\)".*/\1/p' release_key.rs | head -1)" > allowed_signers
  ssh-keygen -Y verify -f allowed_signers -I telepy-release -n telepy-release -s SHA256SUMS.sig < SHA256SUMS
  sha256sum -c --ignore-missing SHA256SUMS
  ```

  You can also paste the key line from that file by hand: `allowed_signers` is one line, `telepy-release <the key>`.

`telepy update` runs this check itself, and so does the Telepy server when it downloads its device helper from a release. Both refuse a release whose `SHA256SUMS` is missing or not signed with a Telepy release key. A mirror that re-signs releases with its own key can set `TELEPY_RELEASE_KEYS` (one or more public key lines, separated by newlines or `;`) to replace the built-in keys.

### Build it yourself

With Rust 1.88 or newer:

```sh
cargo install --locked --git https://github.com/NatLee/telepy telepy-cli
```

That build reports Cargo.toml's version, `0.1.0`. Set `TELEPY_VERSION` while building to stamp another one.

### Update

```sh
telepy update --check        # is a newer release out?
telepy update                # download it, check it against the release's signed SHA256SUMS and replace this telepy
telepy update --to v2.9.0    # a given release (also to go back)
```

What `telepy update` does:

1. Downloads this platform's archive from the release.
2. Refuses it when `SHA256SUMS` isn't signed with a Telepy release key, or the archive's SHA-256 doesn't match it.
3. Writes the new binary next to the old one and puts it in place, then runs its `--version`. On macOS and Linux the old one is kept as a link and the new one replaces it in a single rename, so the path never stands empty.
4. If that fails, puts the old one back.

In a terminal a progress bar shows how far the download is, how fast, and how long is left; it follows the window when you resize it, and says so when no data has come for a few seconds. Ctrl+C before the swap stops with nothing changed. Ctrl+C during the swap waits until the swap is done, so you are never left without telepy. Pipes and scripts get the same plain lines as before.

It needs write access to the folder telepy is in (`sudo telepy update` for `/usr/local/bin`). A telepy installed with `cargo install` or Homebrew is left to those tools. On Windows the old `.exe` is renamed, because a running file can't be deleted, and cleaned up on the next run.

Release builds also look for a newer release on their own:

- at most once a day, in the background, with a two-second timeout;
- only when stderr is a terminal and `CI` is not set;
- when one is out, a single line after a successful command says so.

`TELEPY_NO_UPDATE_CHECK=1` turns that off. `TELEPY_RELEASES_URL` points both the check and `telepy update` at a mirror of `https://github.com/NatLee/telepy/releases`. The latest tag is read from the `/latest` redirect, so no GitHub API rate limit applies.

`telepy doctor` shows the version and whether a newer one is out (a warning, never a failure). A telepy you built yourself never checks on its own.

### Remove telepy

```sh
telepy uninstall --dry-run   # only the list: what would go and what would stay
telepy uninstall             # the list, a question about your ssh config, then "Remove …? [y/N]"
```

`telepy uninstall` lists everything telepy put on this computer before it touches anything. Every ssh host gets its own row, and so do the sign-in, the settings folder, the working files in `~/.ssh/telepy`, the Telepy VPN service, the completion line in your shell's startup file, and telepy itself.

For the ssh config you choose between two ways. **Keep** is the default: the hosts stay, and the server block drops the `telepy _carrier` hop and reaches Telepy's SSH port directly, so `ssh <device>` and VS Code keep working without telepy. **Remove** (`r`, or `--purge`) takes `~/.ssh/telepy.conf`, the files in `~/.ssh/telepy.d`, the Includes and Telepy's blocks in `~/.ssh/config`, and `~/.ssh/telepy_known_hosts` away; your own lines stay. Files it changes keep a `.bak`.

A CLI sign-in is revoked on the server on the way out; an API token keeps working until you revoke it on the API page. The VPN service and a telepy in `/usr/local/bin` need admin rights, so sudo (or Windows' prompt) may ask. If the VPN service can't be removed, telepy stays too, so you can run it again. A telepy from Homebrew or `cargo install` is left to those tools. `--yes` doesn't ask.

### Tab completion

`telepy completions` tells you which line to add to your shell's startup file. For zsh:

```sh
eval "$(telepy completions zsh)"     # in ~/.zshrc
```

| Shell | File | Line |
| --- | --- | --- |
| bash | `~/.bashrc` (macOS: `~/.bash_profile`) | `eval "$(telepy completions bash)"` |
| zsh | `~/.zshrc` | `eval "$(telepy completions zsh)"` |
| fish | `~/.config/fish/config.fish` | `telepy completions fish \| source` |
| PowerShell | `$PROFILE` | `telepy completions powershell \| Out-String \| Invoke-Expression` |
| elvish | `~/.config/elvish/rc.elv` | `eval (telepy completions elvish \| slurp)` |

Besides commands and flags, Tab completes your tunnel names, accounts (`box@` then Tab), `--label`, `--group`, toolbox snippets for `telepy run`, and the device side of `cp` / `scp` (`box:`). Each Tab asks telepy, which answers from a small cache in the config directory and refreshes it from the server at most every 30 seconds, waiting two seconds at most. An unreachable server costs one slow Tab; after that the cached names keep coming. Signing out deletes the cache. Tab completes names; which device you meant to reboot is still up to you.

Old shells: the bash line works in the bash 3.2 that macOS ships (`source <(…)` silently does nothing there, hence `eval`). If your `~/.zshrc` never loads zsh's completion system, the zsh line loads it. Plain `sh`, `dash` and BusyBox `ash` (OpenWrt) have no programmable completion, so there is nothing to add; Tab completes file names there as before. PowerShell needs 5.0 or later.

### Colours

In a terminal telepy colours a few things: tunnel health in `ls` and `status` (online green, degraded yellow, offline dimmed), the ✓ / ✗ / ! of `doctor`, each device's prefix and exit code when `exec` runs on several, HTTP status codes in `api activity`, and `--help`. It sticks to the 16 basic colours plus bold and dim, so it follows your terminal's own palette and old terminals understand it. What the device prints (the output of `exec`) is passed through untouched.

No colour when:

- the output goes to a pipe or a file (`telepy ls | grep …` gets plain text);
- `NO_COLOR` is set, or `CLICOLOR=0`;
- `TERM` is `dumb`, or not set at all (cron, some services);
- a Windows console can't switch to ANSI mode (before Windows 10): you get plain text instead of escape codes.

`--color always` (or `CLICOLOR_FORCE=1`) colours a pipe too, say for `less -R`, and `--color never` turns colour off for one run. The flag wins over the environment.

**Links you can click.** In a terminal known to understand terminal hyperlinks (VS Code, iTerm2, WezTerm, Ghostty, kitty, Alacritty, foot, Windows Terminal, Konsole, GNOME Terminal and other VTE terminals), the web addresses telepy prints are links: Cmd+click or Ctrl+click opens them, even when a long one wraps onto two lines (both halves open the whole address) or sits inside brackets (the bracket and the full stop after it are not part of it). The text you see is the same either way. Elsewhere, and inside tmux or screen, the address stays plain text, and a terminal that spots addresses by itself still lets you click it. `FORCE_HYPERLINK=1` turns links on in a terminal telepy doesn't recognise, and `FORCE_HYPERLINK=0` turns them off; like colour, they never go into a pipe or a file, or with `--color never`.

**Two formats: one for you, one for scripts.** In a terminal telepy lays things out to be read: `doctor`, `status` and `whoami` in small groups with their labels in one column, times in your own time zone with how long ago that was, a ✓ / ! / ✗ in front of what a command did, and a spinner while it waits for the server. Sentences wrap to the window's width, 100 columns at most, and a command inside one stays on one line, so it copies whole. Tables are cut with `…` to fit the window. When that is not enough, a long list such as `api activity` leaves out its least important columns and says which under the table, and a table that still has too many columns (`api tokens` in an 80-column window) shows each row as a small block of its own, so the terminal never folds a row in two. `--help` follows the window too, and `telepy --help` lists the commands by what they are for. When the output goes to a pipe or a file, every command prints its stable format instead: nothing grouped, nothing wrapped, nothing cut, times as the server gave them, no spinner. That is the format scripts have always read, and it has not changed. `--plain` (or `TELEPY_PLAIN=1`) gives that format in a terminal too, and `--json`, where a command has it, is still the best thing to parse.

**Names can't draw on your terminal.** A tunnel, label, LAN host or app name is chosen by someone else, and a terminal acts on control characters: an escape sequence can clear the screen, rewrite a line that was already printed or set the window's title. telepy removes them (and the invisible characters that reorder or hide text) from everything Telepy sends before it prints or stores it, and a table cell is always one line, so a name cannot fake a row. Two things stay as they are: the output of a command you run with `exec` or `run`, which is the device's own output just as with `ssh`, and paths on the device.

## Sign in

```sh
telepy login https://telepy.example.com                 # browser: OAuth + PKCE, loopback callback
telepy login https://telepy.example.com --scope "tunnels:read"            # ask for less than everything
telepy login https://telepy.example.com --no-browser    # print the sign-in URL instead of opening a browser
telepy login https://telepy.example.com --token tpt_…   # a personal API token (the API page → Your tokens); --with-token works too
telepy whoami                                           # who, and with which token / app, scopes, tunnels and expiry
telepy logout
```

The browser sign-in asks for everything the CLI can do (`tunnels:read ssh:exec ssh:files network:scan browser:use proxy:use`), and you choose what to allow on the approval page. Ones an older server doesn't know are left out. See [Scopes](#scopes) for what each one allows.

After you approve, the browser lands on Telepy's "signed in" page. It shows what the CLI may do now and a few commands to try, and it follows the approval page's look from **Site settings → Sign-in**. An older Telepy server without that page gets a small page drawn by the CLI itself.

### CLI sign-ins are not MCP apps

The browser sign-in uses the same OAuth approval as MCP apps, which is why the approval page looks alike. The CLI is still not an MCP app:

- It is listed on the **API** page under **CLI sign-ins**, one per computer, and its calls show up in the API activity. It never appears among MCP apps.
- You sign it out there, or with `telepy logout`.
- Running `telepy login` again on the same computer offers to replace its earlier sign-in.
- Each person keeps at most 10 CLI sign-ins. An 11th signs out the one used least recently.
- Browser sign-in follows the **MCP apps** feature, which an admin can turn off (**Admin → Users & access → Feature permissions**). A token keeps working without it.

### Where the sign-in is kept

The CLI stores an access token and a refresh token:

- **macOS**: in the Keychain, through Apple's own `security` tool. The Keychain then trusts that tool rather than telepy, so it doesn't ask for your Mac's password again after every `telepy update` (it asks at most once more, when a sign-in stored by an older version moves over).
- **Windows**: in the Credential Manager.
- **Linux**, and anywhere with `TELEPY_NO_KEYRING=1` or a keyring that fails: in `credentials.json`, mode 0600, in the config directory. That is `TELEPY_CONFIG_DIR` when set, else `$XDG_CONFIG_HOME/telepy` or `~/.config/telepy` (Windows: `%APPDATA%\telepy`).

`telepy logout` forgets the sign-in and, for a browser sign-in, revokes it on the server. A token stays valid until you revoke it on the API page.

In CI there is nothing to store: see [In CI](#in-ci).

### Your password and two-step sign-in

```sh
telepy password                                    # change your Telepy password
telepy mfa                                         # what is set up: authenticator app, passkeys, recovery codes left
telepy mfa totp add --save-codes telepy-codes.txt  # an authenticator app, with the QR code drawn in the terminal
telepy mfa totp remove                             # turn it off (new phone: remove, then add)
telepy mfa recovery-codes                          # a new set of recovery codes
telepy mfa passkey add                             # a passkey, added in your browser
```

These ask as they go, so they need a terminal. Passwords never show as you type them. Codes do, because each works once: a typo is easy to spot, and someone reading over your shoulder gains nothing. Nothing secret goes on the command line or through a pipe, so they don't run from a script.

- **`telepy password`** asks for your current password and the new one twice, and checks the new one against the web app's rules (at least 8 characters, not your account name, not the current password) before sending it. Changing it signs out every browser signed in to your account, this computer's included: the CLI is not a browser, so there is no "this browser" to spare. `--keep-sign-ins` leaves them signed in. Either way this telepy, your other CLI sign-ins and your API tokens keep working.
- **An account without a password** (Google, single sign-on or passkeys only) sets its first one in the web app, right after signing in: **Preferences → Security**. If it already has two-step sign-in, `telepy password` can set it too, after a code.
- **The first authenticator needs your password.** While your account has no second factor, `telepy mfa totp add` asks for your Telepy password, so a sign-in copied off your laptop can't bind its own authenticator and then pass every "confirm it's you" with it. Once there is a factor, later changes (`totp remove`, `recovery-codes`, adding another) ask for a code from the authenticator app or a recovery code instead.
- **The QR code** is drawn black on white whatever your terminal's colours, so a phone reads it on dark and light themes alike. The key, in groups of four, and the `otpauth://` link are printed under it for typing in by hand. A terminal narrower than the code, or `--no-qr`, skips the drawing.
- **Recovery codes** are shown once: when the first second factor is set up, and when you ask for a new set. `--save-codes <file>` also writes them to a new file only you can read (mode 0600) on macOS and Linux; on Windows the file gets its folder's permissions, so pick a folder of your own. telepy never overwrites a file that is already there. When the account already had a second factor, adding the authenticator app makes no new codes, and telepy says nothing was written.
- **Passkeys go through the browser.** A passkey is made by your browser or phone together with Telepy's own page (WebAuthn), and a terminal can't take part in that. `telepy mfa passkey add` opens **Preferences → Security** in your browser, prints the link and draws it as a QR code so a phone can add a passkey of its own, then waits up to 10 minutes and names the new passkey once it shows up. Renaming and removing passkeys happen there too.

### Administrators: accounts from the terminal

```sh
telepy admin users                                     # every account: admin or not, two-step sign-in, last sign-in, what it waits for
telepy admin users ls --pending                        # sign-ups waiting for approval
telepy admin users create alice --email alice@example.com --role ops --group sre
telepy admin users create bob --email bob@example.com --google
telepy admin users create carol --temporary-password
telepy admin users reset-password dave                 # a one-time reset link
telepy admin users reset-password dave --temporary     # a temporary password instead
telepy admin users approve erin --role ops
telepy admin users decline frank --reason "Not on the team"
```

These are the account actions of the web app's **Users** page, for administrators, in the terminal. They need the browser sign-in of `telepy login` on your own computer: an API token (`TELEPY_TOKEN`, `--token`), a tunnel token or an MCP app is refused, even for the list. And every change asks for a code from your authenticator app or one of your recovery codes, every time, even if you typed one a minute ago. The reason is simple: a sign-in copied off your laptop is a sign-in, not your phone. With both rules it can't create an account or mint a reset link on its own. So an administrator without two-step sign-in turns it on first (`telepy mfa totp add`). An authenticator code works once, so two changes inside the same half minute need two codes: wait for the next one. Codes are typed at a prompt, never on the command line, so these commands need a terminal.

- **Roles and groups by name.** `--role` and `--group` take the names shown under **Users & access** (the whole name, in any case; repeat the flag for more). A name that matches nothing, or more than one, is refused before anything is created, and the code you typed isn't used up.
- **A link or a temporary password.** A new account gets a one-time setup link by default (`--expires 1h|24h|3d|7d`, 3 days unless you say otherwise). `reset-password` sends the same kind of link: they choose the password themselves, their two-step sign-in stays, and every browser signed in as them is signed out (`--keep-sign-ins` leaves them). The link is printed and drawn as a QR code. Telepy sends no email, so you are the postman: send it privately, since whoever opens it picks the password.
- **Temporary passwords** (`create --temporary-password`, `reset-password --temporary`) are 16 characters made on your computer, without look-alikes such as 0 and O, and shown once. They replace it at their next sign-in, and it works for 7 days: telepy prints the last day, and after that they need another one or a reset link. A temporary reset also removes their two-step sign-in and signs them out everywhere, because it is for someone who lost everything; they set two-step sign-in up again after.
- **Google.** `create --google --email <address>` makes an account that is linked to the Google account with exactly that verified address at its first Google sign-in. The server needs Google sign-in set up.
- **Sign-ups.** `ls --pending` shows who asked, how, their note and from where. `approve` lets them in (`--role`, `--group` and `--admin` as with `create`). `decline --reason` keeps the account disabled and deletes it after 7 days; they see the reason when they sign in with the right password.
- **Not here:** disabling accounts, making an existing account an administrator, resetting someone's two-step sign-in, roles and access. Those stay in the web app.

### Meet Tapi

In a terminal, `telepy login` and a clean `telepy doctor` show Tapi, Telepy's little ghost, next to the result. The text beside it wraps to the terminal's width. In a narrow terminal it moves below Tapi, and in a very narrow one Tapi is left out.

Tapi only haunts terminals: piped output never gets a ghost. `NO_COLOR` draws it without colour, and `TELEPY_NO_MASCOT=1` leaves it out for good.

## Everyday commands

![How the CLI reaches your devices](images/en/cli-flow.png)

A target is a tunnel, optionally with a device account: `box` uses the tunnel's default account, `box@pi` uses `pi` (`pi@box` works too). `telepy <command> --help` lists every option of a command and ends with its examples; `telepy examples` prints them by topic (`telepy examples forward`) or by command (`telepy examples lan wake`).

### Find your tunnels

```sh
telepy ls                                  # NAME  HEALTH  LATENCY  ACCOUNTS  LABELS  GROUP  SEEN
telepy ls --label env=prod --online --json
telepy ls --group "Lab"
telepy status box                          # health, public and LAN addresses, uptime, device facts and warnings
```

### SSH, scp and sftp

```sh
telepy ssh box                             # the tunnel's default account
telepy ssh box@pi -- uname -a              # <tunnel>@<account> (pi@box works too)
telepy ssh box -N -L 8080:localhost:80     # forward a port, no shell (see Port forwarding)
telepy ssh box -i ~/.ssh/id_work           # a specific key for both hops
telepy ssh box --ssh-opt "-o ServerAliveInterval=30"   # any other ssh option (repeatable; scp / sftp take it too)
telepy scp ./build.tar.gz box@pi:/tmp/
telepy scp -r box@pi:/var/log/app ./logs
telepy sftp box@pi
telepy rsync -avz --progress ./site box@pi:~/site   # rsync's own options; telepy's (--identity, --ssh-opt, --via) go first
```

These run your system's OpenSSH and log in with **your personal SSH key**, through Telepy's gateway and the tunnel. It is the same path the web's **SSH config** dialog sets up.

`telepy rsync` hands your system's rsync that same ssh as its `-e`, so rsync has to be installed on the device too. rsync keeps its own `-i` (`--itemize-changes`), so the key option is `--identity` there, and an `-e` of your own is refused because it would go around Telepy.

Each run writes two files into `~/.ssh/telepy/` (move that folder with `TELEPY_SSH_DIR`):

- `<alias>.conf`: the generated config, whose ProxyCommand points back at that file;
- `known_hosts-<server>`: Telepy's gateway host key, pinned.

Then it starts OpenSSH with `-F`. Your own `~/.ssh/config` stays untouched.

### Your SSH key

`ssh`, `scp`, `sftp` and `forward` need a personal SSH key that Telepy knows and that the device accepts for that account. Before OpenSSH starts, telepy asks Telepy what happens to the keys this computer offers (the default key files, `-i`, and your ssh-agent), one hop at a time. When something is in the way, it says which hop and how to fix it, instead of leaving you with OpenSSH's `Permission denied (publickey)` and a `Connection closed by UNKNOWN port 65535` for good measure. In a terminal it offers to fix it on the spot:

- **Telepy doesn't know your key**: the web's Keys page opens with the key filled in, you confirm it there, and telepy waits until it shows up. No key on this computer yet? It makes one with `ssh-keygen` first.
- **The key isn't on the device**: telepy puts it on the device's key list for that account only, and waits until Telepy has installed it.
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
✓ this computer    offers 1 key(s): ~/.ssh/id_ed25519
✓ Telepy           knows your key "laptop"
✓ box              online
✗ pi@box           your key isn't in authorized_keys
```

**Why the browser for adding a key**: a key keeps working after the sign-in that added it is gone, so a token or a CLI sign-in may read your keys and place one you already added, but never add a new one. That stays one click in the web, next to the fingerprint telepy printed. Placing a key needs the `ssh:exec` scope, which the browser sign-in has: whoever can run commands as that account could add the key there themselves anyway.

Without a terminal telepy only explains. It stops before OpenSSH when ssh would certainly be refused, and connects anyway when it can't be sure (a key added to the device by hand, a key file it can't read). `--no-check` or `TELEPY_NO_KEY_CHECK=1` skips the check, for example for a hardware token Telepy can't see.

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
telepy config remove nas                   # take one out; update leaves it out from then on
telepy config install --all --file ~/.ssh/config   # into one file only, the way it worked before (update leaves it alone)
```

Each server you sign in to gets its own file in `~/.ssh/telepy.d/`, and `~/.ssh/config` gets one `Include telepy.d/*.conf` at the very top, added once. ssh keeps the first value it reads, so your own `Host *` defaults further down can't override Telepy's host-key pinning or keepalive. The file starts with a few lines saying whose it is and what it holds, and telepy rewrites it whole, so a renamed tunnel simply changes its name and a deleted one is gone. A host only goes when the file is yours on that server, nobody has edited it, and your sign-in isn't limited to some tunnels: with a limit, telepy can't tell a deleted tunnel from one it isn't allowed to see, so it won't keep a file at all. Hand edits are noticed and left alone (in a terminal it offers to replace the file and keeps yours as a backup); your own settings belong in `~/.ssh/config`. Host keys go to `~/.ssh/telepy_known_hosts`, and the keys ssh learned on first contact stay there. Every file it changes or removes is backed up first into the `backups` folder of telepy's settings (`~/.config/telepy/backups`), where no `Include` can reach it. `telepy doctor` says when the file is behind Telepy's tunnel list.

Hosts from the web's SSH config dialog or an earlier telepy live in `~/.ssh/telepy.conf`. When `install` or `update` finds this server's hosts there, it asks: replace them with the new file, delete them all, or keep them. Kept hosts keep their names to themselves, because ssh merges two hosts of the same name line by line, which helps nobody. Without a terminal nothing is asked and nothing moves; `--take-over` replaces them from a script. Like the web dialog, it leaves alone same-named devices that belong to another Telepy server. To have both, set a name prefix in the SSH config dialog ("Several Telepy servers on this computer?").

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

`exec` opens a short-lived session per tunnel through Telepy, runs the command and closes the session (`POST /api/ai/sessions`, then `POST /api/ai/sessions/{id}/exec`). These sessions are treated like an MCP agent's: the same cleanup, command rules and audit. The timeout is 60 s unless you say otherwise. A person may hold only so many of these sessions at once (the site setting **AI Sessions per User**, 3 by default), so with more targets than that the rest wait their turn: the command still runs everywhere, a few devices at a time. Sessions that something else of yours holds (an MCP agent, another `exec`) count too; when they fill every slot, the targets fail with the limit in the message.

The commands show up on the **AI activity** page under the token's name, or under the CLI's app name after a browser sign-in.

### Copy files

```sh
telepy cp box@pi:/var/log/syslog ./syslog
telepy cp ./config.yml box@pi:/etc/app/
telepy cp box/admin@nas:/srv/backup/db.tgz .   # a machine behind the device
```

`cp` copies over SFTP through Telepy's API and needs the `ssh:files` scope. To reach a machine behind the device, write it after a slash: `<tunnel>[@account]/[login@]<host>:<path>`, the host by its label, address or id from `lan ls`. The device's sshd opens the hop and Telepy logs in there with its key; set `TELEPY_LAN_PASSWORD` to log in with a password instead (it's used once and never stored). Nothing is installed on either machine. `scp` is the OpenSSH way and needs your personal SSH key.

When the device side is a folder, or a link to one (`/tmp` on a Mac), the file goes into it under its own name.

A download is written straight to disk (a device folder arrives as one zip). An upload goes in 8 MiB parts, so a proxy in front of Telepy with a request size limit (Cloudflare allows 100 MB) doesn't stop a big file, and a part that drops is sent again.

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

### A whole network (VPN)

```sh
telepy vpn box 192.168.1.0/24                          # every machine on that network, by its own address
telepy vpn box                                         # the device's own networks Telepy knows (yours left out)
telepy vpn box 192.168.1.0/24 --dns-domain corp.lan    # names under corp.lan too, found by the device
telepy vpn box 192.168.1.0/24 --dns-domain corp.lan --dns-server 192.168.1.1   # …or asked of the network's DNS server
telepy vpn box 192.168.1.0/24 --no-carrier             # TCP and DNS only, and nothing runs on the device
telepy vpn box --all                                   # everything through the device: sites see its address
telepy vpn box --all --check --probe 192.168.1.20:22   # try it first, without admin rights
```

`telepy vpn` makes the networks behind a device reachable from this computer until Ctrl+C: `ssh`, a browser, a database client or anything else that speaks TCP connects to `192.168.1.20` as if you were on that network. It adds a network device and routes on this computer, so it needs admin rights; the first run asks how you want to give them (more under **Admin rights** below).

**It leaves the device alone.** Nothing is installed, copied or run there: no shell, no script, no Python. Each connection is the same TCP forward the device's sshd already makes for `ssh -L` and `ssh -D`, so any sshd that allows TCP forwarding works (Dropbear on a router too), and the device's logs show one SSH login with forwards. sshuttle, the tool this resembles, runs a small Python program on the device. `telepy vpn` runs only Telepy's own carrier, when the device already has one (below), and only while the VPN runs; `--no-carrier` leaves even that out.

| | What happens |
| --- | --- |
| On this computer | a network device (`utun` / `tun`; on Windows a Wintun adapter named `telepy`) and a route per network; with `--dns-domain` also `/etc/resolver/<domain>` (macOS), that device's systemd-resolved settings (Linux) or a name resolution policy rule (Windows). Ctrl+C removes them all. If `telepy vpn` is killed instead (or the computer loses power), the network device and its routes go by themselves, and the next `telepy vpn` removes whatever else was left. |
| In between | one SSH connection through Telepy (`ssh -D` on 127.0.0.1). If it drops, `telepy vpn` reconnects after 1, 2, 4… up to 30 seconds, and the network device stays up meanwhile. Ended on Telepy's **Live sessions** page (by you or by someone who manages the tunnel), it stops instead: it says who ended it, takes the VPN down and exits 5. Nothing is revoked; the same command starts it again. When the connection was closed because your access was taken away, it stops with 4 and starting again is refused. |
| On the device | its sshd opens each connection, as the account you logged in with; and the carrier's `vpn-agent` when the device has one (not with `--no-carrier`), only while the VPN runs |
| Names (`--dns-domain`) | this computer answers a name under the domain with a stand-in address from 198.18.128.0/17; a connection to that address goes to the device by name, and the device's sshd looks the name up the device's own way (`/etc/hosts`, its DNS server…) |
| Names (`--dns-server`) | names under the domain are asked of that DNS server instead, over TCP through the device: real answers (every record type), and it works for a Mac device too |
| Connecting | the VPN connects from the device first and lets your program's connection through only once that worked, so a closed port answers "connection refused" at once instead of looking open |

**Admin rights.** Adding a network device and routes needs admin rights, and the first `telepy vpn` asks how it should get them. *Asked each time*: sudo asks for your password (macOS, Linux), or Windows shows its "allow this app" prompt; nothing is installed. *Touch ID* (macOS; offered, and the default, when this account has a fingerprint enrolled, so not on a Mac mini without a Touch ID keyboard): sudo takes your fingerprint instead; telepy turns that on for sudo on the whole Mac with one marked line in `/etc/pam.d/sudo_local`, so every use of sudo gets it, not only telepy. *The Telepy VPN service*: asked once to install it, never after that. `telepy config vpn-admin` shows the way in use and switches (`ask`, `touchid`, `password`, `service`), and `telepy doctor` lists it. Started as root or from an administrator terminal, `telepy vpn` asks nothing, and `--check` never needs any of this.

**The Telepy VPN service** (`telepy vpn-service install`, `remove`, or nothing for its status) is a small resident program that makes the network device for you: a system service on Windows, a LaunchDaemon on macOS, a systemd service on Linux. It starts with the computer, and the system starts it again if it is killed, so rights are never asked a second time. It runs its own copy of telepy in a folder only administrators can change (`C:\Program Files\Telepy`, `/Library/PrivilegedHelperTools/telepy-vpn`, `/usr/local/lib/telepy-vpn`), only the account that installed it can use it, and it carries one VPN at a time. It follows `telepy update`: the release goes to the service, which checks Telepy's signature itself and only moves to a newer version; a service that fell behind is caught up at the next `telepy vpn`. `remove` deletes the service, that folder and your key for it.

**On Windows.** The network device is made by `wintun.dll`, which sits beside `telepy.exe`: Wintun 0.14.1 from the WireGuard project, unchanged, under its own licence (`wintun-LICENSE.txt` in the release zip). It is not part of Telepy. When the file is missing (after a `telepy update` from a version older than this), `telepy vpn` takes it from the same signed Telepy release, and it checks the file's SHA-256 every time before loading it. Routes are added with `netsh`, and they go with the adapter when you press Ctrl+C or close the window. One VPN at a time.

Without networks on the command line, `telepy vpn` takes the device's own networks Telepy learned from it, and leaves out any this computer is on too (routing your own LAN away would cut it); name one to route it anyway. A network that contains the Telepy server itself is fine: the server's addresses keep their own path, so the VPN never routes its own connection into itself. The default covers only the networks the device's own interfaces are on. A device in a cloud network often reaches other subnets through its router: name those too, or use `--all`. Everything else, the internet included, still leaves from this computer, so a "what is my IP" site shows the same address as before; `telepy vpn` says so when it comes up.

**Everything through the device (`--all`).** Use it when you want to leave through the device: a service that only lets the device's address in, or every subnet the device can reach rather than just the one its interface sits on. Sites then see the device's address.

- Two routes (`0.0.0.0/1` and `128.0.0.0/1`) point at the VPN. Your default route is never touched, so a crash can't leave this computer without one, and Ctrl+C puts everything back.
- The Telepy server keeps its own path (one host route per address, looked up again every 30 seconds), because the VPN's own connection runs to it.
- Networks this computer is plugged into stay local: your printer and your router still answer.
- IPv6 is refused while it runs. Otherwise a computer with IPv6 would reach dual-stack sites from its own address, around the VPN. Programs fall back to IPv4 at once.
- **Whoever connects to this computer still gets an answer.** A computer that also serves others would otherwise send its replies into the VPN, where they never arrive. The Telepy server itself is such a computer: every device's tunnel is a connection into it, the one this VPN rides included. So each address connected to a port this computer listens on gets a host route back the way it came: the ones already connected when the VPN starts, and new ones as they show up (a new caller's first connection takes about a second longer). While that route is there, this computer's own connections to that address stay outside the VPN too. It is removed ten minutes after the caller's last connection closes.
- Names are still looked up by your own DNS server when it is on your local network. A public DNS server (`1.1.1.1`) is reached through the device like everything else.
- A DNS server of your own network that sits behind your router (an office DNS server at a private address, say) is not something the device can reach. `telepy vpn` finds that out at the first lookup, which takes about six seconds, says so, and from then on that server keeps its own path outside the VPN.
- A DNS server the device can't ask for another reason (its network blocks it, or the server takes no lookups over TCP) is replaced by the device's own lookup: programs see stand-in addresses from 198.18.128.0/17, as with `--dns-domain`, and the name goes to the device when a connection is made. One line says so, and that server is tried again every five minutes. This needs a device whose sshd takes names, so not a Mac device without a carrier.

**The same network on both sides.** If the device's network is 192.168.1.0/24 and so is yours, routing it whole would cut your own network. `telepy vpn` leaves it out and routes the hosts Telepy knows there one by one instead (from `telepy lan scan` or `telepy lan add`), skipping the addresses that are your own computer, gateway or DNS server here. Name any other host yourself: `telepy vpn box 192.168.1.50`.

**Try it first (`--check`).** `telepy vpn box --check` starts nothing and needs no admin rights. It prints what would be routed, what is left out and why, and what keeps its own path, then opens the SSH connection and reaches a few hosts through the device: the ones a scan saw with an open port, plus any `--probe host:port`. If that works, so will the VPN; if not, the line says which host failed and how.

**Without an SSH key (`--over proxy`).** The VPN can ride Telepy's device proxy instead of your own SSH connection: `telepy vpn box --over proxy`. Each connection then goes to Telepy over the web port, and the device's sshd opens it as before, so nothing changes on the device. It needs `proxy:use` (and the device proxy turned on), not an SSH key; a tunnel token always goes this way, without the flag. Names under `--dns-domain` are looked up by Telepy the device's way, so a Mac device works without `--dns-server`. The device's carrier needs the SSH path, so it isn't used here. Telepy shows it as a proxy session on the tunnel, and the site's limit on connections at once applies (Site settings → **Device proxy** → **Connections per credential and tunnel**, 128 by default). `--check` works the same way.

TCP goes through, and so does DNS: a lookup sent to any DNS server behind the device (UDP port 53) is carried to it as TCP, which every DNS server also speaks. Without the device's carrier, ping and other UDP don't go through, because SSH carries TCP only; they get "packet filtered" at once instead of a silent timeout, and `telepy vpn` says so the first time. Names outside `--dns-domain` stay local. On a Mac device without a carrier `--dns-domain` needs `--dns-server`: Apple's sshd ends the whole SSH connection when asked to reach a name, so use the network's DNS server, addresses (`telepy lan ls box` lists them) or this computer's `/etc/hosts`. An idle connection stays open as long as both ends keep it (an SSH session left alone for an hour is fine). Access follows the same rules as `telepy ssh`: you need `tunnels:read`, your personal SSH key and an account you may use on the device, and the device's sshd must allow TCP forwarding (`telepy vpn` tells you when it doesn't). Telepy shows you as an SSH session on the tunnel while it runs.

**How connections end, and how many at once.** A connection your program closes is closed on the device right away. A half-close is passed on too, so a program that finishes sending and then waits for the answer gets it. Once one side has finished, the other may stay silent for two minutes before the VPN lets the connection go, the rule a Linux NAT router applies as well; a connection open both ways has no such limit. Every connection also takes a place in `ssh` on this computer. On macOS and Linux `telepy vpn` raises the number of files it and ssh may open, which leaves room for thousands. On Windows ssh can open 256 files and that number is fixed, so the VPN carries about 230 connections at once: past that a new connection is refused at once (one line says so) and gets through again as soon as others close. With `--over proxy` there is no ssh in the way, and the limit is the device proxy's (128 connections by default, a site setting). A connection whose far end never closes is kept by ssh itself until it does. If those fill ssh up and it stays full for 30 seconds, `telepy vpn` starts ssh again: the connections open through the VPN are cut at that moment, and programs reconnect. The device's SSH server has a limit of its own as well; when it is the one that is full, a line says so. With a carrier from v2.38.0 or newer on the device, connections don't go through ssh's forwarding at all, and none of ssh's limits apply: see below.

**The device's carrier: ping, UDP, and TCP in one session.** Devices added the automatic or web-port way (and those using the built-in SSH client) already have Telepy's carrier in the login account's `~/.ssh`. When the device has one, `telepy vpn` starts that carrier's `vpn-agent` for as long as the VPN runs, in a session of its own on the same SSH connection (on Windows, whose OpenSSH can't share a connection, a second one). It works only through that session's input and output, writes no files, needs no root, and ends with the session (Ctrl+C, a dropped connection, a killed `telepy`). `--no-carrier` leaves it out. It adds:

- **ping**, where the account may ping without root (Linux: `net.ipv4.ping_group_range`; macOS: always);
- **every kind of UDP** (NTP, SNMP, syslog, a LAN DNS server over UDP…), from the device's address;
- **names looked up by the device** for `--dns-domain`, also on a Mac device.
- **TCP connections inside that same session**, with a carrier from v2.38.0 or newer. They no longer each take a place in `ssh` on your computer or in the device's SSH server, so neither limit counts (the 256 files of ssh on Windows included). A connection is closed on the device the moment the VPN lets it go, even when its far end never closes. And one that can't be made says why: refused, no route from the device, or no answer. `telepy vpn` says "TCP connections … go through it" when this is in use; with an older carrier TCP stays on ssh's forwarding as before. When the device's sshd limits forwarding (`AllowTcpForwarding` off, or `PermitOpen` set), TCP stays on sshd's forwarding so those rules still decide, and one line says so; `telepy vpn` finds out at the start by asking the device to reach a port nobody uses.

Nothing is installed for it: when the device has no carrier, or one from an earlier release, `telepy vpn` says so and carries TCP and DNS through ssh as before. A device gets a current carrier when its service is set up again (the tunnel page's Device to Telepy tab). On this computer the engine reaches that session through a local port on 127.0.0.1 that only answers a one-time token kept in a file only you can read.

### A browser on the device's network

```sh
telepy browse ports box                        # what the device itself serves: ports and their URLs
ID=$(telepy browse box http://192.168.1.1/)   # a browser on the device's network (browser:use); prints its id
telepy browse text "$ID" --selector main
telepy browse shot "$ID" -o router.png
telepy browse click "$ID" --text "Status"
telepy browse type "$ID" "#q" "uptime" --enter
telepy browse go "$ID" http://192.168.1.1/logs
telepy browse ls
telepy browse close "$ID"
```

`browse` drives a **scripted browser**: a real Chromium that browses as if it sat on the device. It sees the device's LAN, its localhost and its public IP, so it can reach a router's admin page, an intranet dashboard, or a site that only allows that IP or region.

- One action at a time, each limited to 30 s.
- Each browser is a full Chromium and counts against your per-person session limit (**AI Sessions per User** in Site settings). It suits scripted checks, screenshots and small scraping jobs. It is not a crawler, and the server would like to keep it that way.
- Browsers close themselves when idle.
- Every action is in the AI activity log. Typed text is logged by its length only, unless you add `--show`.
- Tunnels that ask for step-up refuse them.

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

## Command reference

Every command also takes `--server <url>` and `--token tpt_…` (or `TELEPY_URL` and `TELEPY_TOKEN`) to choose the server and the credential for that run, and `--color auto|always|never`.

<details>
<summary>Every command, what it does and the scope it needs</summary>

| Command | What it does | Scope |
| --- | --- | --- |
| `telepy login <url>` | Sign in through the browser; `--token` / `--with-token` signs in with a token, `--scope` and `--no-browser` as above | — |
| `telepy logout` | Forget the sign-in; a browser sign-in is also revoked on the server | — |
| `telepy whoami` | Who you are, with which token or app, scopes, tunnels and expiry | — |
| `telepy password` | Change your Telepy password; every browser signed in to your account is signed out unless `--keep-sign-ins` | — |
| `telepy mfa` | Two-step sign-in: what is set up (`--json`); `totp add` (`--no-qr`, `--save-codes`), `totp remove`, `recovery-codes` (`--save-codes`), `passkey add` (in your browser) | — |
| `telepy admin users` | Administrators: the accounts (`--pending`: sign-ups waiting, `--json`); `create <name>` (`--email`, `--admin`, `--role`, `--group`, `--google`, `--temporary-password`, `--expires`), `reset-password <name>` (`--temporary`, `--keep-sign-ins`), `approve <name>`, `decline <name>` (`--reason`). `telepy login` only, a code for every change | — |
| `telepy ls` | Tunnels with health, latency, accounts, labels and group; `--label`, `--group`, `--online`, `--json` | `tunnels:read` |
| `telepy status <tunnel>` | One tunnel: health, public and LAN addresses, uptime, device facts and warnings | `tunnels:read` |
| `telepy ssh <target>` | SSH into the device; `-N`, `-L`, `-R`, `-D`, `-i`, `--ssh-opt`, `--via`, a command after `--` | `tunnels:read` + your SSH key |
| `telepy scp [-r] <from>… <to>` | Copy with scp; the remote side is `<tunnel>[@account]:<path>` | `tunnels:read` + your SSH key |
| `telepy sftp <target>` | Open sftp to the device | `tunnels:read` + your SSH key |
| `telepy rsync [rsync options…] <from>… <to>` | Sync with rsync over the same ssh; `--identity`, `--ssh-opt`, `--via` go before rsync's options | `tunnels:read` + your SSH key |
| `telepy forward <target> <host>[:port]` | Bring a port behind the device to this computer (`ssh -L`); `--open`, `--local`, `--https` | `tunnels:read` + your SSH key |
| `telepy vpn-service [status\|install\|remove]` | The optional service that lets `telepy vpn` start without asking for admin rights; `status` (the default) says what is installed and in use | none |
| `telepy config vpn-admin [ask\|touchid\|password\|service]` | Show or choose how `telepy vpn` gets admin rights on this computer (`ask` = ask again at the next run; `touchid` on macOS only) | none |
| `telepy vpn <target> [<network>…]` | Reach whole networks behind the device until Ctrl+C (TCP and DNS, names under `--dns-domain`, optionally from `--dns-server`; ping and UDP through the device's carrier when it has one); with `--no-carrier` nothing runs on the device; reconnects by itself; needs admin rights, asked the way you chose | `tunnels:read` + your SSH key |
| `telepy config install` | Put your devices into a file of their own in `~/.ssh/telepy.d/`, included at the top of `~/.ssh/config`; tunnels (`box@root` for one account) or `--all`, `--print`, `--file`, `--via ssh` or `--via web` to keep to one port, `--take-over` | `tunnels:read` |
| `telepy config update` | Bring that file up to date with Telepy; `--check`, `--json`, `--take-over` | `tunnels:read` |
| `telepy config remove` | Take tunnels out of that file; `--all` deletes it | — |
| `telepy config tidy` | Simplify an ssh config; `--check`, `--wildcards`, `--yes`, `--file`; no sign-in needed | — |
| `telepy exec <targets> -- <command>` | Run a command on one or more devices; `--label`, `--group`, `-u`, `--timeout` (default 60, at most 600), `--wait-approval`, `--json` | `ssh:exec` |
| `telepy cp <from> <to>` | Copy a file to or from a device (or a machine behind it: `<tunnel>/[login@]<host>:<path>`) over SFTP | `ssh:files` |
| `telepy sessions` | Live sessions on your tunnels; for a laptop's ssh, `VIA` says which of Telepy's ports it came in on | `tunnels:read` |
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
| `telepy lan rm <tunnel> <host>` | Remove a host by id, address or label | `tunnels:manage` |
| `telepy browse <target> [url]` | Open a scripted browser and print its id (same as `browse open`) | `browser:use` |
| `telepy browse ls` / `go` / `text` / `shot` / `click` / `type` / `close` | List the browsers this sign-in has open, or act on one by its id | `browser:use` |
| `telepy api tokens` | Your tokens with their call summary | — |
| `telepy api activity` | Calls made with your tokens and CLI sign-ins (see [The call log](#the-call-log)) | — |
| `telepy keys` | Your SSH keys in Telepy and which of them this computer has; `--json` | — |
| `telepy keys add [file]` | Add this computer's key: the Keys page opens with it filled in and you confirm it there; `--name`, `--device <target>` | — |
| `telepy keys check <target>` | Hop by hop, whether `telepy ssh` gets in; `--yes` puts your key on the device's list for that account, `--json` | `tunnels:read` (`--yes`: `ssh:exec`) |
| `telepy doctor` | Check the server, the sign-in, scopes, expiry, the local ssh tools and the version | — |
| `telepy update` | Update telepy; `--check`, `--to <version>` | — |
| `telepy uninstall` | Remove telepy from this computer after listing everything it put here; `--dry-run`, `--yes`, `--purge` (ssh hosts too) | — |
| `telepy completions [shell]` | Print the Tab completion script for bash, zsh, fish, powershell or elvish; without a shell, which line to add where | — |
| `telepy examples [topic\|command]` | Examples by topic (`forward`, `network`…) or by command (`lan wake`); without one, the topics. `--output` adds what each example prints. No sign-in needed | — |

</details>

### Exit codes

- `exec` and `run` on a single target exit with the remote command's code. It is 124 when the command timed out and was killed, and 255 when Telepy refused it or couldn't run it.
- With several targets, `exec` exits 1 when any of them failed.
- `ssh`, `scp` and `sftp` exit with OpenSSH's code, or 1 when the key check stopped them before OpenSSH started (the reason is printed).
- Telepy refusing the sign-in (HTTP 401: the token expired, was revoked or is wrong) exits 3, so CI can tell "replace the token" apart.
- Telepy accepting it but not allowing the request (HTTP 403: a scope, a feature or a permission is missing) exits 4.
- `vpn` exits 0 after Ctrl+C, **5** when someone pressed End on the Live sessions page (you included), and 4 when the connection was closed because access was taken away or the feature turned off. 5 is used for nothing else, so whatever keeps a VPN running can tell "asked to stop" from a failure: a systemd unit with `Restart=on-failure` takes `RestartPreventExitStatus=4 5`, a shell loop stops on them. It only stops for an end that is its own: one that happened at the moment its connection dropped, of a session that lived exactly as long as that connection did. Anything else is a dropped network, and it reconnects.
- Any other error from Telepy exits 1 and prints the server's message.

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
- **It can't manage other people's accounts.** The administrators' account commands (`telepy admin users`) refuse every token, an administrator's included: they take the browser sign-in of `telepy login` only, with a code for every change ([Administrators: accounts from the terminal](#administrators-accounts-from-the-terminal)).
- **It can't add SSH keys.** It can read your key list and put a key you already added on a device's list (with `ssh:exec`), but adding a key happens in the web: `telepy keys add` opens it for you.
- **Step-up tunnels refuse it.** Tunnels that ask you to confirm it's you refuse tokens, exactly like MCP agents.
- **You choose when it expires.** Pick a number of days, a date, or **Never**. A token that never expires works until someone revokes it, so the dialog asks you to confirm that, the list keeps it marked, and Telepy tells you once when it has gone unused for 90 days (it does not revoke it for you). Admins have two site settings for this: **Personal API tokens may never expire** (on by default; off = every new personal token needs a date) and **API token lifetime (days)** (new tokens must then expire within that many days, and **Never** is gone whatever the switch says). Tokens that already exist are not changed. Revoking takes effect at once.
- **Admins can switch it off.** Admins can turn the **API tokens** feature off for everyone, a role or one person (**Admin → Users & access → Feature permissions**), and that person's tokens stop working. Other features turned off for you (web terminal, file manager, …) are refused to your tokens too, with 403 `feature_disabled`.
- **A disabled account suspends it.** If an admin disables your account, your tokens and CLI sign-ins are suspended, not revoked. They are refused while the account is off and work again once it is enabled.

### Scopes

| Scope | Where it happens | Lets the token | CLI commands |
| --- | --- | --- | --- |
| `tunnels:read` | in Telepy only | list tunnels, status, uptime, accounts, the generated ssh config, live sessions | `ls`, `status`, `ssh`, `scp`, `sftp`, `config install`, `config update`, `sessions`, `lan ls` |
| `ssh:exec` | a shell on the device | open exec sessions and run commands (command rules apply), read recordings and snippets | `exec`, `run`, `recordings`, `snippets` |
| `ssh:files` | SFTP on the device | every SFTP operation | `cp` |
| `network:scan` | from the device to its network | LAN scans (MCP `lan_scan`, the scan REST route) | — |
| `browser:use` | a browser in Telepy, online through the device | scripted browsers through a device: the MCP browser tools and `/api/browser/sessions*` | `browse` |
| `proxy:use` | from the device onwards, no shell | connections that leave from the device to any `host:port` it can reach (`/ws/proxy/`, the proxy address) | `proxy`, `vpn` |
| `tunnels:manage` | in Telepy only | create / change / delete / share tunnels, labels, LAN hosts, end sessions (tokens only) | `sessions end`, `lan add` / `rm` |

Everything except `tunnels:read` and `tunnels:manage` logs in to the device as one of the tunnel's accounts, and only `ssh:exec` opens a shell there. The web shows each scope's code next to its name wherever you grant one.

`tunnels:read` covers the LAN hosts behind a device too (`telepy lan ls`, `GET /api/reverse/lan/topology`).

`ssh`, `scp` and `sftp` only need `tunnels:read`. Telepy hands over the ssh config, and from there your system's OpenSSH logs in with your personal SSH key through the gateway.

### Tunnel tokens

A personal token is you. That's the wrong fit for a build server or a nightly job: it sees every tunnel you can use, and it stops the day your account does. A **tunnel token** belongs to one tunnel instead. (Earlier versions called it a machine token, and the API paths still do: `…/machine-tokens`.)

Create one on the tunnel's page: **Access → Tunnel tokens → New tunnel token**. Only the tunnel's owner and people with Admin on it can.

- **One tunnel.** It sees and reaches that tunnel only. Sharing, groups and roles don't apply to it.
- **One account.** You pick the account on the device when you create it; it can't log in as any other. If that account is later removed from the tunnel, the token can't log in at all.
- **It always sees its tunnel.** `tunnels:read` is part of every tunnel token: without it nothing else works.
- **No managing.** It can't carry `tunnels:manage`: no key changes, sharing, deleting, or new tokens. `browser:use` and `proxy:use` are available but reach past the device, so the dialog says so when you tick them. With `proxy:use` you can also hold it to a list of destinations: see [Keeping a device to one destination](proxy.md#keeping-a-device-to-one-destination).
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

`telepy ssh`, `scp`, `sftp`, `rsync` and `forward` go over SSH with a personal SSH key, which a tunnel token doesn't have. They say so and point at `exec`, `cp`, `proxy` and `vpn`. `telepy vpn` does work: it goes through Telepy's device proxy by itself (see **Without an SSH key** under the VPN), so give the token `proxy:use`.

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

Each row holds the time, the person, the token or app, the method and **route template** (never the query string), the tunnel, status, duration and IP. MCP rows read `MCP <tool>`, with status 200, or 400 plus the start of the error when the tool returned one.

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

- Writes made with a token (sharing, labels, LAN hosts, ending sessions…) also leave a `token_call` entry in the tunnel's **Logs**.
- Log rows are written in batches in the background. If the queue is full, calls are dropped and counted; requests never wait.
- Every call keeps its own row and time; calls are never merged. Rows are kept for 90 days and go with a deleted user.
- Each token or sign-in keeps its latest 20,000 rows (a site setting), so a busy one (a tunnel token polling every second) only pushes out its own old rows, never anyone else's. Its oldest successful reads go first; failures and changes stay longest.
- Counts don't depend on those rows: **Call volume** above the activity list, and the per-token summaries, read hourly counts kept for 400 days. Pick a period (24 h to 90 days) to see calls and failures over time and the most-called routes.
- An administrator sets the three limits under **Site settings → Registration & keys**: rows per token, rows on the whole site, and days of hourly counts. A token at its own limit loses only its own oldest rows, and the activity page says how far its detail goes back. If the whole site reaches its limit, the oldest rows go whoever they belong to, and **All API activity** warns administrators so they can raise it.
- The call log is not hash-chained: it is high-volume, and deleting one person's rows would break a chain. The `token_call` events in **Logs** are chained.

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
| `TELEPY_NO_UPDATE_CHECK=1` | No daily look for a newer release |
| `TELEPY_NO_KEY_CHECK=1` | Skip the key check before `ssh` / `scp` / `sftp` / `forward`, like `--no-check` |
| `TELEPY_RELEASES_URL` | A mirror of the releases page, for the update check and `telepy update` |
| `TELEPY_RELEASE_KEYS` | Release public keys to trust instead of the built-in ones (for a re-signing mirror) |
| `TELEPY_NO_MASCOT=1` | No Tapi next to `login` and `doctor` |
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
- **`Permission denied (publickey)`.** Run `telepy keys check <tunnel>[@account]`: it says which hop turns the key away (Telepy doesn't know it, it expired, it isn't on the device for that account, step-up…) and fixes what it can with `--yes`. `telepy ssh` runs the same check first. In the web, the tunnel's **SSH config** dialog shows the same thing ("Make sure your key gets you in").
- **ssh warns "connection is not using a post-quantum key exchange algorithm".** OpenSSH 10.1 and newer print three lines like this when the SSH server they end up talking to has no post-quantum key exchange. With Telepy that server is the device's own, not Telepy: Telepy's SSH port has one, and the warning is about the last stretch, from your computer to the device's sshd. OpenSSH 9.0 or newer on the device ends it (also check that its `KexAlgorithms` doesn't leave those algorithms out). `telepy vpn` replaces the three lines with one that says so. It is a warning, not an error: the connection works and is encrypted as it always was.
- **`telepy vpn` says "DNS server … can't be asked through the device".** A lookup your computer sent to that DNS server went into the VPN, and the device could not get an answer from it. The rest of the line says what happens next: the server stays on your own network (it was your own network's), the device looks names up itself, or nothing can be done and names asked of that server won't resolve. In the last case, set a DNS server the device can reach, or give the device Telepy's carrier (set its service up again the automatic way), which carries DNS as UDP from the device.
- **Neither of Telepy's ports can be reached.** telepy says what each one answered. A network that only lets HTTPS out still reaches the web port, so when both fail the server itself is usually down or unreachable from here: `telepy doctor` checks the server. With `--via ssh` or `--via web` only that port is tried.
- **403 `token_scope`.** The token lacks the scope this command needs (see [Scopes](#scopes)). Create a token that has it, or sign in again with `--scope`.
- **403 `token_route`.** That endpoint isn't open to tokens at all: your account, two-step settings and the tokens themselves are managed in the web only.
- **404 for a tunnel you can see in the web.** The token is limited to other tunnels.
- **403 `feature_disabled`.** An admin turned that feature off for you, and your tokens get the same answer as the web.
- **A tunnel refuses your token or `browse`.** It asks for step-up. Tokens and scripted browsers can't confirm it's you, so use the web for that tunnel.
- **Everything is refused after your account was disabled.** Tokens and CLI sign-ins are suspended, not revoked. They work again once an admin enables the account.
- **`exec` stops at a command rule.** A rule holds the command for approval. Add `--wait-approval` to keep waiting (up to 10 minutes).
- **`telepy update` can't replace the binary.** It needs write access to telepy's folder (`sudo telepy update` for `/usr/local/bin`). Installed with `cargo install` or Homebrew? Update with those.
- **"Only admins can see other people's API activity."** Leave out `--all` / `--user` to see your own.

## For maintainers: release builds

<details>
<summary>How a GitHub release builds, signs and attaches the CLI</summary>

Publishing a GitHub release (`gh release create v2.7.0 …`) runs `.github/workflows/release-cli.yml`:

1. The five targets are built from that tag, with `TELEPY_VERSION` set to the tag without its `v`.
2. Each build is smoke-tested: `telepy --version` must print that version.
3. The files are attested and attached to the release with their `.sha256` files.
4. A `SHA256SUMS` is added, signed with the `RELEASE_SIGNING_KEY` secret (an OpenSSH ed25519 private key). Without that secret the release job fails.

You can also run the workflow by hand from the Actions tab. With a tag, it (re)attaches the files to that existing release. Without one, it is a trial build whose files stay as the run's artifacts.

A tag from before version stamping, such as `v2.8.0`, can be given builds the same way; its CLI reports Cargo.toml's `0.1.0`. Every Telepy release from `v2.8.0` on carries the CLI built from it, and there are no separate CLI tags.

</details>
