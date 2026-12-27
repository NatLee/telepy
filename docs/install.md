# Installing a Telepy server

<p align="center"><b>English</b> | <a href="./install.zh-TW.md">繁體中文</a> | <a href="./install.ja.md">日本語</a></p>

One command takes a machine with Docker to a running Telepy, with its administrator already created. The same command, run again with `--upgrade`, moves it to a newer release. This page covers what it asks, what it does, how to put HTTPS in front, and what to do when something stops halfway.

If you would rather build Telepy from its source, the [project README](../README.md#quick-start) has that way too.

## One command

You need a Linux server (amd64 or arm64) or a Mac with Docker and the Compose plugin (2.20 or newer). Docker Desktop and OrbStack work on a Mac.

```bash
curl -fsSL https://github.com/NatLee/telepy/releases/latest/download/install.sh | sh -s -- --domain telepy.example.com
```

`--domain` is the name (or IPv4 address) that devices and browsers use to reach this server. It ends up in every device's SSH settings and in the host key each device remembers, so pick one that will stay: a DNS name that points here is best. Leave it out and the installer asks for it on the terminal; with no terminal it stops and asks you to add it. `--domain localhost` is for a trial on this one machine, since no device elsewhere can reach "localhost" and mean you.

The installer runs as your user. If that user can't use Docker, it says so; run it with `sudo` or join the `docker` group.

<details>
<summary>Every option</summary>

| Option | What it does | Default |
| --- | --- | --- |
| `--domain <name>` | This server's name or IPv4 address | asked |
| `--ssh-domain <name>` | A separate name for devices' SSH, when the web name goes through a CDN or an HTTP-only proxy | the same as `--domain` |
| `--public-url <url>` | The address people open, e.g. `https://telepy.example.com` (your HTTPS proxy) | none |
| `--dir <path>` | Where Telepy lives | `~/telepy` |
| `--name <name>` | Name of this Telepy on the host, for running a second one (lowercase letters, digits, `-`, `_`) | `main` |
| `--web-port <port>` | Port of the web page, API and WebSockets | `8787` |
| `--ssh-port <port>` | Port devices dial for their tunnels | `24242` |
| `--local-only` | Publish the web port on 127.0.0.1 only | every interface |
| `--admin <name>` | The administrator account to create | `admin` |
| `--link-file <path>` | Write the administrator's setup link to this file instead of the terminal | the terminal |
| `--version <x.y.z>` | Install this release instead of the newest | the newest |
| `--upgrade` | Move an existing install to the newest release (or to `--version`) | |
| `-y`, `--yes` | Ask nothing | |

Each option can also come from the environment (`TELEPY_DOMAIN`, `TELEPY_DIR`, `TELEPY_WEB_PORT`, …, `TELEPY_UPGRADE=1`), which is handy when `curl … | sh` gets no arguments. `sh install.sh --help` lists them all.

</details>

## What it does

1. Checks Docker, the Compose version, the processor type and that the two ports are free.
2. Downloads one release's files (the Compose file, `.env.example`, Traefik's configuration) and checks them against the release's `SHA256SUMS`, whose signature is checked with Telepy's release key when `ssh-keygen` is there. A file that doesn't match stops everything before anything is written.
3. Writes `.env` from `.env.example` with your choices and a fresh random `INTERNAL_API_TOKEN`. `SECRET_KEY` stays empty: the backend generates one into the data folder on its first start.
4. Pulls the prebuilt images from GitHub's container registry (`ghcr.io/natlee/telepy-server`, `-frontend`, `-kasm-browser`, for amd64 and arm64).
5. Prepares the database and creates the administrator **before any port is published**, so nobody who happens to find the fresh page first can sign up and become the admin.
6. Starts everything, waits for the backend to report healthy, opens the page once through Traefik and runs `telepy-server doctor`.

What lands in the install folder:

| Path | What it is |
| --- | --- |
| `.env` | Your settings. Only readable by you |
| `docker-compose.yml`, `src/configs/traefik/dynamic.yml`, `.env.example`, `VERSION` | The release's files; replaced on upgrade |
| `telepy-data/` | The database, the generated `secret_key`, downloaded data |
| `ssh/ssh_host_keys/` | The SSH gateway's host keys, which every device remembers |
| `telepy-logs/` | Logs |
| `backups/` | One archive per upgrade |
| `.telepy-install` | Marks the folder as installed by the installer, and how far it got |

Back up `telepy-data/` and `ssh/ssh_host_keys/` together. A database without its `secret_key` can't open the secrets it keeps, and new host keys make every device treat the server like a stranger.

From then on it is an ordinary Compose project: `cd ~/telepy` and `docker compose ps`, `docker compose logs -f backend`, `docker compose exec backend telepy-server doctor` all work as usual.

## Signing in the first time

At the end the installer shows a setup link for the administrator. It works once, for 24 hours, and leads to a page where you choose the password. The link is as good as a password, so it is printed on the terminal only, not into the output a script might log. Without a terminal it goes into a file that only you can read (`admin-setup-link.txt` in the install folder, or the file given with `--link-file`); delete it afterwards.

Until there is HTTPS in front, the page is plain HTTP, and a password typed into it crosses the network readable. From another computer, open it through SSH instead:

```bash
ssh -L 8787:127.0.0.1:8787 you@telepy.example.com
```

and use `http://localhost:8787` in the link. That is for the password only: add devices from the server's real address, since Telepy writes the address you opened the page with into their settings. Lost or expired link:

```bash
cd ~/telepy && docker compose exec backend telepy-server reset-password admin
```

## HTTPS in front

For everyday use, put an HTTPS proxy in front of the web port (Caddy, nginx, Nginx Proxy Manager, a cloud load balancer) and tell Telepy about it in `.env`:

- `PUBLIC_URL=https://telepy.example.com`, the address people open. Passkeys and MCP connectors need it.
- `TRUSTED_PROXY_IPS`, the proxy's address as Traefik sees it. Forwarded headers from anywhere else are ignored. Not sure which address? Leave it empty, open **Admin → Server health → How Telepy sees your address** through the proxy, and the address shown there is the one to write down.

Then `docker compose up -d` in the install folder. With a proxy on the same machine, `WEB_BIND_IP=127.0.0.1` (or `--local-only` at install time) keeps the plain-HTTP port off the network. A proxy running in another Docker container can't reach 127.0.0.1, so leave it empty in that case.

Devices don't go through the web proxy: they dial the SSH port (`24242`) directly, so let that through the firewall. If the web name sits behind a proxy that only carries web traffic, give SSH a name of its own with `SSH_SERVER_DOMAIN`.

## Upgrading

```bash
curl -fsSL https://github.com/NatLee/telepy/releases/latest/download/install.sh | sh -s -- --upgrade
```

(add `--dir` if it isn't `~/telepy`). In order, it:

1. Downloads and checks the new release, then pulls its images while the old version keeps running. If the pull fails, nothing has changed.
2. Stops Telepy and backs up `telepy-data/`, the host keys, `.env` and the release files into `backups/telepy-<old version>-<time>.tar.gz`. If the backup fails, the old version is started again.
3. Replaces the release files and sets `TELEPY_VERSION` in `.env`. Your values stay. A variable new in this release is added commented out, so nothing changes until you set it.
4. Starts the new version and waits for it to be healthy.

Run without `--upgrade` (or `--version` / `TELEPY_VERSION`, which pick the release to go to), the installer only makes sure the installed version is running; it never upgrades by surprise. A saved copy of `install.sh` asks for the release it came with, so use the command above, which always fetches the newest. It also won't install an older release over a newer one: database changes go one way.

**Going back** means restoring the backup. In the install folder, as root on Linux (the containers own the data files), and with the name of the backup you want from the list in place of the one here:

```bash
ls backups/
b=backups/telepy-2.52.0-20261227-101500.tar.gz
now=$(date +%Y%m%d-%H%M%S); r=restore-$now; k=after-upgrade-$now; a=telepy-logs/backend/audit-anchors.log
test -s $b && mkdir $r && tar -xzf $b -C $r &&
  test -s $r/telepy-data/db.sqlite3 && test -s $r/.env && test -s $r/ssh/ssh_host_keys/ssh_host_ed25519_key &&
  docker compose down && unset TELEPY_VERSION &&
  mkdir $k && mv telepy-data ssh/ssh_host_keys .env $k/ && { test ! -f $a || mv $a $k/; } &&
  mv $r/telepy-data $r/.env . && mv $r/ssh/ssh_host_keys ssh/ && cp -R $r/. . && rm -rf $r &&
  docker compose up -d
```

The archive is unpacked and checked (database, `.env`, host keys) in a new folder before Telepy stops. What it replaces isn't deleted: the upgraded data, the host keys, `.env` and the audit log's checkpoints move to a new `after-upgrade-…` folder. If it ends before Telepy stops, nothing has changed: delete the `restore-…` folder it made and start over. Anything that happened after the upgrade (new tunnels, sign-ins, logs) is not in the backup.

## When it stops halfway

Run the same command again. An install that stopped after writing `.env` (a pull that timed out, a port someone else grabbed in the meantime) continues with the same settings and secrets. Its administrator gets a new link instead of a second account. An upgrade that stopped after its backup continues to the new version and keeps that one backup.

The installer refuses a folder it didn't set up: a folder with other files in it, or a git checkout of Telepy. It also won't start an installed Telepy whose database or host keys have gone missing, because an empty database would let the next visitor sign up as administrator. Restore them from `backups/` first.

An installer that was killed (a reboot, `kill -9`) can leave `.telepy-install.lock` behind; once you are sure no installer is running, delete that folder and run the command again.

The installer expects the Docker daemon on the same machine: with `DOCKER_HOST` pointing at another one, the containers would look for the data folders over there.

## Checking the download yourself

`curl … | sh` runs whatever arrives. To read the script first, or for automation, where a download cut short shouldn't run at all:

```bash
cd "$(mktemp -d)"
base=https://github.com/NatLee/telepy/releases/latest/download
curl -fsSLO $base/install.sh -O $base/SHA256SUMS -O $base/SHA256SUMS.sig &&
  curl -fsSLO https://raw.githubusercontent.com/NatLee/telepy/main/src/backend-api/src/release_key.rs &&
  echo "telepy-release $(sed -n 's/^ *"\(ssh-ed25519 [^"]*\)".*/\1/p' release_key.rs | head -1)" > allowed_signers &&
  ssh-keygen -Y verify -f allowed_signers -I telepy-release -n telepy-release -s SHA256SUMS.sig < SHA256SUMS &&
  grep -q ' install.sh$' SHA256SUMS &&
  sha256sum -c --ignore-missing SHA256SUMS &&
  sh install.sh --domain telepy.example.com
```

It is the same key and the same check as for the `telepy` command line ([the command line guide](./cli.md) explains it); on a Mac, `shasum -a 256 -c` stands in for `sha256sum -c`. The images carry build provenance too: `gh attestation verify oci://ghcr.io/natlee/telepy-server:3.0.0 --repo NatLee/telepy`.

## From a git checkout to the images

A server that runs from a git checkout can switch to the release images without reinstalling. In its `.env`, with the [release](https://github.com/NatLee/telepy/releases) you want as the version:

```bash
TELEPY_IMAGE_PREFIX=ghcr.io/natlee/telepy-
TELEPY_VERSION=3.0.0
```

then `docker compose pull && docker compose up -d --no-build`. Data, keys and settings stay where they were. A `docker-compose.override.yml` that sets its own `image:` (a `telepy-server:prod` tag, say) still wins, so remove those lines first and check with `docker compose config --images`. Leave both empty to build from the checkout again. The installer's `--upgrade` only manages folders it set up itself, so such a server upgrades by changing `TELEPY_VERSION` (after a backup).

Prebuilt images come with the default script policy (`CSP_SCRIPT_SRC` empty). Changing it means building the frontend from source.
