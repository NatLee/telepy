# The `telepy` command line and personal API tokens

<p align="center"><b>English</b> | <a href="./cli.zh-TW.md">繁體中文</a> | <a href="./cli.ja.md">日本語</a></p>

`telepy` is Telepy in your terminal. It lists your tunnels, takes `ssh`, `scp` and `sftp` straight to a device, runs a command on one device or on every device with a label, copies files, shows and ends live sessions, plays terminal recordings and runs toolbox snippets. It's for anyone who finds opening a web page a lot of ceremony for one `uptime`.

Scripts and CI use the same commands. Instead of a browser sign-in, they carry a **personal API token**.

Tokens and CLI sign-ins live on the **API** page in the web (sidebar **Integrations → API**), which has four tabs:

- **CLI sign-ins**: every computer you ran `telepy login` on.
- **Your tokens**: create, check and revoke tokens.
- **What a token can call**: every endpoint, with a copy-ready `curl` and the matching `telepy` command.
- **Activity**: what your tokens and CLI sign-ins did.

This page covers installing and signing in. The rest of the guide has its own pages:

- [Everyday commands](cli-commands.md): finding tunnels, SSH, your SSH key and `~/.ssh/config`, running commands, copying files, LAN hosts, port forwarding, the Commands page.
- [A device's network](cli-vpn.md): `telepy vpn` and `telepy browse`.
- [Tokens, scripts and the call log](cli-tokens.md): what a token can do, scopes, tunnel tokens, CI, curl, MCP clients, the call log.
- [Command reference](cli-reference.md): the commands and the scope each needs, exit codes, environment variables, troubleshooting, release builds.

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
try { $k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Environment"); $raw = [string]$k.GetValue("Path", "", "DoNotExpandEnvironmentNames")
if (@($raw -split ";" | ForEach-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd("\") }) -notcontains $dir) { $k.SetValue("Path", ((@($raw.TrimEnd(";"), $dir) | Where-Object { $_ }) -join ";"), "ExpandString"); [Environment]::SetEnvironmentVariable("TelepyPathRefresh", "1", "User"); [Environment]::SetEnvironmentVariable("TelepyPathRefresh", $null, "User") } } catch { Write-Warning "Could not add $dir to your PATH ($_); run telepy as $dir\telepy.exe" }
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

With Rust 1.89 or newer:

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

When telepy is in a folder only an admin can change (`/usr/local/bin`, where the install command puts it), just run `telepy update`: it says before the download that sudo may ask for your password, and only the last step, putting the new telepy in place, runs through sudo. That step checks the signature and the SHA-256 again itself. Say no, or get the password wrong, and nothing has changed. Where nobody can type a password (a script, cron), it stops before the download; there, run it as root with `sudo telepy update`. A telepy installed with `cargo install` or Homebrew is left to those tools. On Windows the old `.exe` is renamed, because a running file can't be deleted, and cleaned up on the next run.

Release builds also look for a newer release on their own:

- at most once a day, in the background, with a two-second timeout;
- only when stderr is a terminal and `CI` is not set;
- when one is out, a single line after a successful command says so.

`TELEPY_NO_UPDATE_CHECK=1` turns that off. `TELEPY_RELEASES_URL` points both the check and `telepy update` at a mirror of `https://github.com/NatLee/telepy/releases`. The latest tag is read from the `/latest` redirect, so no GitHub API rate limit applies.

`telepy doctor` shows the version and whether a newer one is out (a warning, never a failure). A telepy you built yourself never checks on its own.

### Remove the telepy CLI

This is about the `telepy` command, not about a tunnel. Your tunnels stay in Telepy, and one that runs on this computer keeps running. To delete a tunnel, use `telepy rm <tunnel>` or the web; to take one off the device it runs on, see how on [Linux, macOS](./device-join.md#removing-it) or [Windows](./device-join.md#testing-first-what-stays-removing-it).

```sh
telepy uninstall --dry-run   # only the list: what would go and what would stay
telepy uninstall             # the list, a question about your ssh config, then "Remove …? [y/N]"
```

`telepy uninstall` lists everything the CLI put on this computer before it touches anything. Every ssh host gets its own row, and so do the sign-in, the settings folder, the working files in `~/.ssh/telepy`, the Telepy VPN service, the completion line in your shell's startup file, and telepy itself.

For the ssh config you choose between two ways. **Keep** is the default: the hosts stay, and the server block drops the `telepy _carrier` hop and reaches Telepy's SSH port directly, so `ssh <device>` and VS Code keep working without the CLI. **Remove** (`r`, or `--purge`) takes `~/.ssh/telepy.conf`, the files in `~/.ssh/telepy.d`, the Includes and Telepy's blocks in `~/.ssh/config`, and `~/.ssh/telepy_known_hosts` away; your own lines stay, and so does that last file while a tunnel on this computer still checks Telepy with it (a Windows PC that was joined with the one-line command does). Files it changes keep a `.bak`.

A CLI sign-in is revoked on the server on the way out; an API token keeps working until you revoke it on the API page. The VPN service and a telepy in `/usr/local/bin` need admin rights, so sudo (or Windows' prompt) may ask. If the VPN service can't be removed, the CLI stays too, so you can run it again. A telepy from Homebrew or `cargo install` is left to those tools. `--yes` doesn't ask.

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

Besides commands and flags, Tab completes your tunnel names, accounts (`box@` then Tab), `--label`, `--group`, toolbox snippets for `telepy run`, the device side of `cp` / `scp` (`box:`), and the LAN hosts behind a device (`ssh box/` or `cp box/` then Tab, `forward box` then Tab, `lan show box` then Tab). Each Tab asks telepy, which answers from a small cache in the config directory and refreshes it from the server at most every 30 seconds, waiting two seconds at most. An unreachable server costs one slow Tab; after that the cached names keep coming. Signing out deletes the cache. Tab completes names; which device you meant to reboot is still up to you.

Old shells: the bash line works in the bash 3.2 that macOS ships (`source <(…)` silently does nothing there, hence `eval`). If your `~/.zshrc` never loads zsh's completion system, the zsh line loads it. Plain `sh`, `dash` and BusyBox `ash` (OpenWrt) have no programmable completion, so there is nothing to add; Tab completes file names there as before. PowerShell needs 5.0 or later.

### Colours

In a terminal telepy colours a few things: tunnel health in `ls` and `status` (online green, degraded yellow, offline dimmed), the ✓ / ✗ / ! of `doctor`, each device's prefix and exit code when `exec` runs on several, HTTP status codes in `api activity`, and `--help`. It sticks to the 16 basic colours plus bold and dim, so it follows your terminal's own palette and old terminals understand it. What the device prints (the output of `exec`) is passed through untouched.

No colour when:

- the output goes to a pipe or a file (`telepy ls | grep …` gets plain text);
- `NO_COLOR` is set, or `CLICOLOR=0`;
- `TERM` is `dumb`, or not set at all (cron, some services);
- a Windows console can't switch to ANSI mode (before Windows 10): you get plain text instead of escape codes.

`--color always` (or `CLICOLOR_FORCE=1`) colours a pipe too, say for `less -R`, and `--color never` turns colour off for one run. The flag wins over the environment.

**Links you can click.** In a terminal known to understand terminal hyperlinks (VS Code, iTerm2, WezTerm, Ghostty, kitty, Alacritty, foot, Windows Terminal, Konsole, GNOME Terminal and other VTE terminals), the web addresses telepy prints are links: Cmd+click or Ctrl+click opens them, also when one sits inside brackets (the bracket and the full stop after it are not part of it). The text you see is the same either way. In a sentence telepy prints, a long address is never broken in two: it stays whole on a line of its own and your terminal folds it, so a click or a copy gets all of it in any terminal. In a value beside its label (as `telepy status` and `telepy doctor` list them), or on a page telepy draws again (a menu, `telepy examples`), a long one can still run onto a second line; where addresses are links, both halves open the whole address. Elsewhere, and inside tmux or screen, the address stays plain text, and a terminal that spots addresses by itself still lets you click it. `FORCE_HYPERLINK=1` turns links on in a terminal telepy doesn't recognise, and `FORCE_HYPERLINK=0` turns them off; like colour, they never go into a pipe or a file, or with `--color never`.

**Two formats: one for you, one for scripts.** In a terminal telepy lays things out to be read: `doctor`, `status` and `whoami` in small groups with their labels in one column, times in your own time zone with how long ago that was, a ✓ / ! / ✗ in front of what a command did, and a spinner while it waits for the server. Sentences wrap to the window's width, 100 columns at most, and a command inside one stays on one line, so it copies whole. Tables are cut with `…` to fit the window. When that is not enough, a long list such as `api activity` leaves out its least important columns and says which under the table, and a table that still has too many columns (`api tokens` in an 80-column window) shows each row as a small block of its own, so the terminal never folds a row in two. `--help` follows the window too, and `telepy --help` lists the commands by what they are for. When the output goes to a pipe or a file, every command prints its stable format instead: nothing grouped, nothing wrapped, nothing cut, times as the server gave them, no spinner. That is the format scripts have always read, and it has not changed. `--plain` (or `TELEPY_PLAIN=1`) gives that format in a terminal too, and `--json`, where a command has it, is still the best thing to parse.

**Names can't draw on your terminal.** A tunnel, label, LAN host or app name is chosen by someone else, and a terminal acts on control characters: an escape sequence can clear the screen, rewrite a line that was already printed or set the window's title. telepy removes them (and the invisible characters that reorder or hide text) from everything Telepy sends before it prints or stores it, and a table cell is always one line, so a name cannot fake a row. Two things stay as they are: the output of a command you run with `exec` or `run`, which is the device's own output just as with `ssh`, and paths on the device.

### Language

telepy speaks English, Traditional Chinese (`zh-TW`) and Japanese (`ja`): `--help`, `telepy examples`, the menus, what a command prints and the errors, which also say what to do next. It follows your computer's language. The first `telepy login` asks once (not when `TELEPY_LANG` is set, with `--with-token`, or in a pipe), and you can change your mind any time:

```sh
telepy language            # a menu
telepy language ja         # straight to Japanese
telepy language auto       # follow this computer again
TELEPY_LANG=en telepy ls   # for one run
```

It stays in English when:

- the output goes to a pipe or a file, or with `--plain` or `--json`: scripts read the same words on every computer;
- the terminal may not be able to show the characters: a character set other than UTF-8, `TERM` is `linux` (a Linux machine's own text console) or `dumb`, or an old Windows console whose system language is another one. Setting `TELEPY_LANG` shows them anyway;
- your computer uses any other language. Simplified Chinese gets the Traditional Chinese texts.

If your terminal shows boxes instead of characters, its font lacks them: type `telepy language en`, which is plain letters on purpose. Commands, options, paths and scopes are the same in every language, and so is what your devices and the server say. Tab completion explains itself in English. The sample output in these pages is the English one.

## Sign in

```sh
telepy login                                            # asks for the server's address; Enter takes the one you used last
telepy login https://telepy.example.com                 # browser: OAuth + PKCE, loopback callback
telepy login https://telepy.example.com --scope "tunnels:read"            # ask for less than everything
telepy login https://telepy.example.com --no-browser    # print the sign-in URL instead of opening a browser (you still approve on this computer)
telepy login https://telepy.example.com --device        # sign in with a code you approve on any device, e.g. over SSH
telepy login https://telepy.example.com --no-device     # never with a code, even over SSH
telepy login https://telepy.example.com --token tpt_…   # a personal API token (the API page → Your tokens); --with-token works too
telepy whoami                                           # who, and with which token / app, scopes, tunnels and expiry
telepy logout
```

Left out, the address is asked for in a terminal: type it as it stands in your browser's address bar (a whole page's address pasted in works too), and a mistyped one is asked for again. The server you last signed in to is offered, also after `telepy logout`. In a script nothing is asked: give the address on the line.

You don't have to run `telepy login` first. In a terminal, a command that needs a sign-in offers one on the spot when there is none, when the stored one is gone, or when it has expired, and then carries on with what you typed:

```
$ telepy ls
Your sign-in to telepy.example.com has expired. Sign in again now? [Y/n]
```

It asks before the command does anything, and a no leaves you with the usual error. A script is never asked (no terminal, `--json`, `--plain`, CI, or a token in `--token` / `TELEPY_TOKEN`): it gets that error and its exit code as before. A sign-in that was revoked moments ago, while its access token is still good, is only noticed by the command's first request, which then fails as before.

The browser sign-in asks for what the CLI needs day to day (`tunnels:read ssh:exec ssh:files network:scan browser:use proxy:use tunnels:join`), and you choose what to allow on the approval page. `tunnels:join`, which lets `telepy join` put machines on your account, starts unticked there. Two scopes are not asked for up front: deciding who uses your tunnels (`tunnels:share`) and deleting them (`tunnels:delete`). If you signed in with the browser, a command that needs one, such as `telepy share add` or `telepy rm`, signs you in again on a terminal to ask for it, and the approval page has you confirm before it can be ticked. With a token, off a terminal or with `telepy share … --yes` it stops instead and says what is missing. `telepy share ls`, which only lists, works without; it leaves out the login accounts, the end dates and the groups' own rows, and says why. Scopes an older server doesn't know are left out. See [Scopes](cli-tokens.md#scopes) for what each one allows.

After you approve, the browser lands on Telepy's "signed in" page. It shows what the CLI may do now and a few commands to try, and it follows the approval page's look from **Site settings → Sign-in**. An older Telepy server without that page gets a small page drawn by the CLI itself.

### Sign in with a code

The usual sign-in comes back to this computer: the approval page hands its answer to a port that telepy opened here. Over SSH, or on a computer without a desktop, there is no browser here to do that. Signing in with a code fixes it (it is OAuth's device authorization grant, RFC 8628):

```text
$ telepy login https://telepy.example.com --device
To approve the CLI, open this address on any device and enter the code:

  https://telepy.example.com/oauth/device

  Code: BCDF-GHJK

Waiting for approval… (Ctrl+C to stop)
✓ Signed in to https://telepy.example.com as alice (credentials in the config file).
```

Open the address on your phone or laptop, sign in to Telepy there if you aren't already, type the code, and choose what the CLI may do, as on the usual approval page. The terminal finishes a few seconds after you approve. A code works once and lasts 10 minutes.

- **Picked by itself.** Without `--device`, `telepy login` uses a code when this looks like an SSH session (`SSH_CONNECTION` or `SSH_TTY` is set), or on Linux and BSD when there is no desktop (neither `DISPLAY` nor `WAYLAND_DISPLAY`), and says so in one line. A `BROWSER` variable counts as having a browser: VS Code Remote sets it to send addresses back to your own computer, and the usual sign-in works there. `--device` asks for a code anywhere, `--no-device` never uses one, and `--no-browser` keeps its old meaning (the usual sign-in, approved on this computer, no browser started).
- **Off until an admin turns it on**, in **Site settings → Sign-in**. A server without it keeps the usual sign-in and says the approval has to happen on this computer; with `--device` telepy stops and says so.
- **Only type a code you just got from your own terminal.** If someone sends you a code or a link to approve, they are trying to get into your account. The approval page says the same, and shows where the request came from next to where you are.
- **A little less trust.** The computer name the CLI sends can't be checked, so a sign-in with a code never replaces an earlier sign-in "from the same computer" (the 10-sign-in limit below still applies), and it can't run `telepy admin users`. It can't get `tunnels:share` either, because what it shares would outlive it: to share from that computer, use an [API token](cli-tokens.md#sharing-with-a-token).

### CLI sign-ins are not MCP apps

The browser sign-in uses the same OAuth approval as MCP apps, which is why the approval page looks alike. The CLI is still not an MCP app:

- It is listed on the **API** page under **CLI sign-ins**, one per computer (a sign-in with a code is one per sign-in), and its calls show up in the API activity. It never appears among MCP apps.
- You sign it out there, or with `telepy logout`.
- Running `telepy login` again on the same computer offers to replace its earlier sign-in (not with a code: see above).
- Each person keeps at most 10 CLI sign-ins. An 11th signs out the one used least recently.
- Browser sign-in follows the **MCP apps** feature, which an admin can turn off (**Admin → Users & access → Feature permissions**). A token keeps working without it.

### Where the sign-in is kept

The CLI stores an access token and a refresh token:

- **macOS**: in the Keychain, through Apple's own `security` tool. The Keychain then trusts that tool rather than telepy, so it doesn't ask for your Mac's password again after every `telepy update` (it asks at most once more, when a sign-in stored by an older version moves over).
- **Windows**: in the Credential Manager.
- **Linux**, and anywhere with `TELEPY_NO_KEYRING=1` or a keyring that fails: in `credentials.json`, mode 0600, in the config directory. That is `TELEPY_CONFIG_DIR` when set, else `$XDG_CONFIG_HOME/telepy` or `~/.config/telepy` (Windows: `%APPDATA%\telepy`).

`telepy logout` forgets the sign-in and, for a browser sign-in, revokes it on the server. A token stays valid until you revoke it on the API page.

In CI there is nothing to store: see [In CI](cli-tokens.md#in-ci).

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
- **An account without a password** (it signs in with Google, single sign-on or a passkey) has nothing to type here. Its first authenticator is set up in the web app, under **Preferences → Security**, where Google or single sign-on can confirm it's you. If it has a passkey already, `telepy mfa totp add` works from here too, with a recovery code. A first password is set in that same place, or with `telepy password` once there is a second factor. The exception is an account that signs in through single sign-on: while that provider is switched on it [doesn't get a password](./accounts.md#setting-a-first-password), and `telepy password` says so before you type anything.
- **The first authenticator needs your password.** While your account has no second factor, `telepy mfa totp add` asks for your Telepy password, so a sign-in copied off your laptop can't bind its own authenticator and then pass every "confirm it's you" with it. Once there is a factor, later changes (`totp remove`, `recovery-codes`, adding another) ask for a code from the authenticator app or a recovery code instead. telepy asks only for what your account still has: once the recovery codes are used up, that's the authenticator's code. An account with nothing but a passkey then has no code to type, and telepy sends you to **Preferences → Security**.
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

These are the account actions of the web app's **Users** page, for administrators, in the terminal. They need the browser sign-in of `telepy login` on your own computer: a sign-in with a code, an API token (`TELEPY_TOKEN`, `--token`), a tunnel token or an MCP app is refused, even for the list (so run them on your own computer, where `telepy login` signs in through the browser). And every change asks for a code from your authenticator app or one of your recovery codes, every time, even if you typed one a minute ago. The reason is simple: a sign-in copied off your laptop is a sign-in, not your phone. With both rules it can't create an account or mint a reset link on its own. So an administrator without two-step sign-in turns it on first (`telepy mfa totp add`). An authenticator code works once, so two changes inside the same half minute need two codes: wait for the next one. Codes are typed at a prompt, never on the command line, so these commands need a terminal.

- **Roles and groups by name.** `--role` and `--group` take the names shown under **Users & access** (the whole name, in any case; repeat the flag for more). A name that matches nothing, or more than one, is refused before anything is created, and the code you typed isn't used up.
- **A link or a temporary password.** A new account gets a one-time setup link by default (`--expires 1h|24h|3d|7d`, 3 days unless you say otherwise). `reset-password` sends the same kind of link: they choose the password themselves, their two-step sign-in stays, and every browser signed in as them is signed out (`--keep-sign-ins` leaves them). The link is printed and drawn as a QR code. Telepy sends no email, so you are the postman: send it privately, since whoever opens it picks the password.
- **Temporary passwords** (`create --temporary-password`, `reset-password --temporary`) are 16 characters made on your computer, without look-alikes such as 0 and O, and shown once. They replace it at their next sign-in, and it works for 7 days: telepy prints the last day, and after that they need another one or a reset link. A temporary reset also removes their two-step sign-in and signs them out everywhere, because it is for someone who lost everything; they set two-step sign-in up again after.
- **Google.** `create --google --email <address>` makes an account that is linked to the Google account with exactly that verified address at its first Google sign-in. The server needs Google sign-in set up.
- **Sign-ups.** `ls --pending` shows who asked, how, their note and from where. `approve` lets them in (`--role`, `--group` and `--admin` as with `create`). `decline --reason` keeps the account disabled and deletes it after 7 days; they see the reason when they sign in with the right password.
- **Not here:** disabling accounts, making an existing account an administrator, resetting someone's two-step sign-in, roles and access. Those stay in the web app.

### Meet Tapi

In a terminal, `telepy login` and a clean `telepy doctor` show Tapi, Telepy's little ghost, next to the result. The text beside it wraps to the terminal's width. In a narrow terminal it moves below Tapi, and in a very narrow one Tapi is left out.

Tapi only haunts terminals: piped output never gets a ghost. `NO_COLOR` draws it without colour, and `TELEPY_NO_MASCOT=1` leaves it out for good.
