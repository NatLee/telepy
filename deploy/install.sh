#!/bin/sh
# Telepy server installer: one command from a machine with Docker to a running Telepy.
#
#   curl -fsSL https://github.com/NatLee/telepy/releases/latest/download/install.sh | sh -s -- --domain telepy.example.com
#
# It downloads one Telepy release (docker-compose.yml, .env.example, Traefik's dynamic.yml), checks it against the
# release's signed SHA256SUMS, writes .env, pulls the prebuilt images, creates the administrator before any port
# is published, starts the stack and runs `telepy-server doctor`. Run it again with --upgrade to move to a newer
# release: the new images are pulled before anything stops, and the data, keys and .env are backed up first.
# An install or upgrade that stopped halfway is picked up where it stopped by running the same command again.
# `sh install.sh --help` lists every option; docs/install.md explains them.
#
# Telepy 伺服器安裝腳本：一行指令，從裝好 Docker 的機器到跑起來的 Telepy。下載某一版的 compose 檔，對照簽過名的
# SHA256SUMS，寫 .env，拉預建映像，在任何連接埠打開之前先建立管理員，啟動並跑 doctor。加 --upgrade 再跑一次就升級：
# 停機前先拉好新映像，資料、金鑰與 .env 先備份。做到一半停掉的安裝或升級，再跑同一個指令就從停下的地方接著做。
#
# The whole script is one function called on the last line, with stdin from /dev/null: under `curl | sh` the shell
# reads the script from stdin, and a command that reads stdin (`docker compose run`) would otherwise eat the rest
# of it. A download cut short defines half a function and runs nothing.
# 整支腳本是最後一行才呼叫的函式，stdin 接 /dev/null：`curl | sh` 時 shell 從 stdin 讀腳本，會讀 stdin 的指令
# （`docker compose run`）不然會把還沒執行的部分吃掉。下載到一半斷掉的話，函式不完整、什麼都不會執行。

set -eu

# The release job replaces this with the release's version (2.41.0); a copy from the repository asks for the newest.
# 發版時換成那一版的版本號；直接從 repo 拿的這份會去找最新版。
STAMPED_VERSION="@TELEPY_VERSION@"

# Telepy's release public keys, one per line (the same as src/backend-api/src/release_key.rs; a test keeps them equal).
# 發行公鑰（跟 release_key.rs 同一把；有測試盯著兩邊一樣）。
RELEASE_KEYS="ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMGstD1s9wwcEgRDbhlk3JLY1Rvf+Af+6C/nysjKj/jD telepy-release"

RELEASES_URL=${TELEPY_RELEASES_URL:-https://github.com/NatLee/telepy/releases}
DEFAULT_IMAGE_PREFIX=${TELEPY_IMAGE_PREFIX:-ghcr.io/natlee/telepy-}
BUNDLE=telepy-server.tar.gz
MARKER=.telepy-install
LOCKDIR=.telepy-install.lock
HEALTH_WAIT=${TELEPY_HEALTH_WAIT:-240}
UPGRADE_CMD="curl -fsSL https://github.com/NatLee/telepy/releases/latest/download/install.sh | sh -s -- --upgrade"
WEB_WAIT=${TELEPY_WEB_WAIT:-90}

# ── output ──────────────────────────────────────────────────────────────────────────────────
if [ -t 2 ] && [ -z "${NO_COLOR:-}" ]; then
    B=$(printf '\033[1m') D=$(printf '\033[2m') R=$(printf '\033[31m') Y=$(printf '\033[33m') G=$(printf '\033[32m') N=$(printf '\033[0m')
else
    B='' D='' R='' Y='' G='' N=''
fi
say() { printf '%s\n' "$*" >&2; }
step() { printf '%s==>%s %s\n' "$B" "$N" "$*" >&2; }
ok() { printf '%s✓%s %s\n' "$G" "$N" "$*" >&2; }
warn() { printf '%s!%s %s\n' "$Y" "$N" "$*" >&2; }
die() {
    printf '%s✗ %s%s\n' "$R" "$*" "$N" >&2
    exit 1
}

usage() {
    cat <<'EOF'
Telepy server installer (Docker Compose).

Usage:
  curl -fsSL https://github.com/NatLee/telepy/releases/latest/download/install.sh | sh -s -- [options]
  sh install.sh [options]

Install:
  --domain <name>       This server's host name or IPv4 address, as devices and browsers reach it.
                        Asked on the terminal when missing; `localhost` only for a trial on this machine.
  --ssh-domain <name>   A separate name for devices' SSH, when the web name sits behind a CDN / HTTP proxy
  --public-url <url>    The web address people open, e.g. https://telepy.example.com (your HTTPS proxy)
  --dir <path>          Where Telepy lives (default: ~/telepy)
  --name <name>         Name of this Telepy on the host, for a second one (default: main; a-z 0-9 - _)
  --web-port <port>     Port of the web page, REST API and WebSockets (default: 8787)
  --ssh-port <port>     Port devices dial for their tunnels (default: 24242)
  --local-only          Publish the web port on 127.0.0.1 only (an HTTPS proxy on this host, or ssh -L)
  --admin <name>        The administrator account to create (default: admin)
  --link-file <path>    Write the administrator's setup link to this file (mode 600) instead of the terminal
  --version <x.y.z>     Install this release instead of the newest

Later:
  --upgrade             Move an existing install to the newest release (or to --version): pull, back up, restart
  -y, --yes             Ask nothing; without --domain that is an error
  -h, --help            This text

Every option can come from the environment too, for `curl … | sh` without arguments:
  TELEPY_DOMAIN, TELEPY_SSH_DOMAIN, TELEPY_PUBLIC_URL, TELEPY_DIR, TELEPY_NAME, TELEPY_WEB_PORT, TELEPY_SSH_PORT,
  TELEPY_LOCAL_ONLY=1, TELEPY_ADMIN, TELEPY_LINK_FILE, TELEPY_VERSION, TELEPY_UPGRADE=1, TELEPY_YES=1

For scripts, download first and run the file, so a cut-off download can't run:
  curl -fsSLo install.sh https://github.com/NatLee/telepy/releases/latest/download/install.sh && sh install.sh …
EOF
}

# ── values (they end up in .env, which holds one VAR=value per line, unquoted) ─────────────
truthy() {
    case "$1" in 1 | true | yes | on) return 0 ;; esac
    return 1
}
# 1–65535, no leading zero (Compose reads 08787 as 8787, so it would slip past the "two ports differ" check).
is_port() {
    case "$1" in '' | 0* | *[!0-9]*) return 1 ;; esac
    [ ${#1} -le 5 ] && [ "$1" -le 65535 ]
}
# A DNS name or an IPv4 address. IPv6 literals are refused: the SSH configs Telepy writes can't take them as a host.
# Each label 1–63 characters, not starting or ending with a hyphen (the backend refuses those and falls back).
is_host() {
    case "$1" in '' | *[!A-Za-z0-9.-]* | .* | *. | -* | *-) return 1 ;; esac
    [ ${#1} -le 253 ] || return 1
    rest=$1
    while [ -n "$rest" ]; do
        label=${rest%%.*}
        case "$label" in '' | -* | *-) return 1 ;; esac
        [ ${#label} -le 63 ] || return 1
        [ "$label" != "$rest" ] || break
        rest=${rest#*.}
    done
}
# http(s)://host[:port] with no path, as Site settings → Server accepts it.
is_url() {
    rest=${1#http://}
    [ "$rest" != "$1" ] || rest=${1#https://}
    [ "$rest" != "$1" ] || return 1
    host=${rest%%:*}
    if [ "$host" != "$rest" ]; then is_port "${rest#*:}" || return 1; fi
    is_host "$host"
}
is_name() {
    case "$1" in '' | [!a-z0-9]* | *[!a-z0-9_-]*) return 1 ;; esac
    [ ${#1} -le 32 ]
}
# What the backend keeps as a user name unchanged: it trims hyphens from both ends.
is_user() {
    case "$1" in '' | -* | *- | *[!A-Za-z0-9.@+_-]*) return 1 ;; esac
    [ ${#1} -le 150 ]
}
is_version() {
    case "$1" in '' | *[!0-9.]* | .* | *. | *..*) return 1 ;; esac
    old_ifs=$IFS
    IFS=.
    # shellcheck disable=SC2086
    set -- $1
    IFS=$old_ifs
    [ $# -eq 3 ] && [ -n "$1" ] && [ -n "$2" ] && [ -n "$3" ]
}
# Is dotted version $1 older than $2?
older() {
    [ "$1" = "$2" ] && return 1
    first=$(printf '%s\n%s\n' "$1" "$2" | sort -t. -k1,1n -k2,2n -k3,3n | head -n 1)
    [ "$first" = "$1" ]
}

# ── the terminal (stdin is the script itself under `curl | sh`, so questions go to /dev/tty) ─
ask() { # <prompt> → the answer on stdout; end of input = no answer
    printf '%s%s%s: ' "$B" "$1" "$N" >/dev/tty
    IFS= read -r answer </dev/tty || return 1
    printf '%s' "$answer"
}
confirm() { # <question> → 0 = yes; no terminal or --yes = yes
    [ -n "$TTY" ] || return 0
    printf '%s%s%s [Y/n]: ' "$B" "$1" "$N" >/dev/tty
    IFS= read -r answer </dev/tty || return 1
    case "$answer" in '' | y | Y | yes | Yes) return 0 ;; esac
    return 1
}

# ── tools ───────────────────────────────────────────────────────────────────────────────────
have() { command -v "$1" >/dev/null 2>&1; }
fetch() { # <url> <file>
    if have curl; then
        curl -fsSL --retry 3 --connect-timeout 20 -o "$2" "$1"
    elif have wget; then
        wget -q -O "$2" "$1"
    else
        die "neither curl nor wget is installed"
    fi
}
# The tag the newest release redirects to (…/releases/latest → …/releases/tag/v2.41.0).
latest_version() {
    url=''
    if have curl; then
        url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$RELEASES_URL/latest") || return 1
    elif have wget; then
        url=$(wget -S --spider "$RELEASES_URL/latest" 2>&1 | sed -n 's/^ *[Ll]ocation: *\([^ ]*\).*/\1/p' | tail -n 1 | tr -d '\r')
    fi
    v=${url##*/}
    v=${v#v}
    is_version "$v" || return 1
    printf '%s' "$v"
}
sha256_of() {
    if have sha256sum; then
        sha256sum "$1" | cut -d' ' -f1
    elif have shasum; then
        shasum -a 256 "$1" | cut -d' ' -f1
    elif have openssl; then
        openssl dgst -sha256 -r "$1" | cut -d' ' -f1
    else
        die "no SHA-256 tool (sha256sum, shasum or openssl) to check the download with"
    fi
}
# 32 random bytes as 64 hex digits, or nothing (the caller refuses anything else: an empty INTERNAL_API_TOKEN would
# leave the remote browser on its public build-time password).
random_hex() {
    h=''
    if have openssl; then h=$(openssl rand -hex 32 2>/dev/null) || h=''; fi
    if [ ${#h} -ne 64 ]; then h=$(od -An -v -N32 -tx1 /dev/urandom 2>/dev/null | tr -d ' \n') || h=''; fi
    is_token "$h" || h=''
    printf '%s' "$h"
}

is_token() {
    case "$1" in *[!0-9a-f]*) return 1 ;; esac
    [ ${#1} -eq 64 ]
}

# ── key=value files (.env, the marker) ──────────────────────────────────────────────────────
kv_get() { # <file> <KEY> → the value of the last uncommented KEY= line, or nothing
    sed -n "s/^$2=//p" "$1" | tail -n 1
}
kv_set() { # <file> <KEY> <value>: replace the uncommented KEY= line, else a commented one, else append
    if grep -q "^$2=" "$1"; then
        awk -v k="$2" -v v="$3" 'BEGIN { p = k "=" } index($0, p) == 1 { print p v; next } { print }' "$1" >"$1.tmp"
    elif grep -Eq "^# ?$2=" "$1"; then
        awk -v k="$2" -v v="$3" '!done && ($0 ~ "^# ?" k "=") { print k "=" v; done = 1; next } { print }' "$1" >"$1.tmp"
    else
        cp "$1" "$1.tmp" && printf '%s=%s\n' "$2" "$3" >>"$1.tmp"
    fi
    mv "$1.tmp" "$1"
}
kv_del() { # <KEY> <file>
    grep -v "^$1=" "$2" >"$2.tmp" || true
    mv "$2.tmp" "$2"
}
env_keys() { sed -n 's/^#\{0,1\} \{0,1\}\([A-Z][A-Z0-9_]*\)=.*/\1/p' "$1" | sort -u; }
# Variables a compose file interpolates (${VAR…}).
compose_vars() {
    awk '{ while (match($0, /\$\{[A-Za-z_][A-Za-z0-9_]*/)) { print substr($0, RSTART + 2, RLENGTH - 2); $0 = substr($0, RSTART + RLENGTH) } }' "$1" | sort -u
}
marker_get() { [ -f "$DIR/$MARKER" ] && kv_get "$DIR/$MARKER" "$1" || true; }
marker_set() { # <KEY> <value> … : one atomic rewrite
    if [ -f "$DIR/$MARKER" ]; then
        cp "$DIR/$MARKER" "$DIR/$MARKER.new" || die "cannot write $DIR/$MARKER.new"
    else
        printf '# Written by Telepy'"'"'s install.sh: this directory is an installed Telepy. Keep it.\n' >"$DIR/$MARKER.new" || die "cannot write $DIR/$MARKER.new"
    fi
    while [ $# -ge 2 ]; do
        if [ -n "$2" ]; then kv_set "$DIR/$MARKER.new" "$1" "$2"; else kv_del "$1" "$DIR/$MARKER.new"; fi
        shift 2
    done
    kv_set "$DIR/$MARKER.new" updated "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    mv "$DIR/$MARKER.new" "$DIR/$MARKER" || die "cannot write $DIR/$MARKER"
}

# ── Docker ──────────────────────────────────────────────────────────────────────────────────
# compose_with <compose file> <env file> [compose arguments…]: Compose with an explicit env file and without any
# exported variable the file or the compose file uses — an old SECRET_KEY in a shell profile, a PROJECT_NAME from
# another tool or a PROXY_BIND would otherwise win over .env. DOCKER_HOST and the like are kept.
compose_with() {
    cf=$1 ef=$2
    shift 2
    (
        for k in $(env_keys "$ef") $(compose_vars "$cf") COMPOSE_FILE COMPOSE_PROJECT_NAME COMPOSE_PROFILES COMPOSE_ENV_FILES; do
            case "$k" in PATH | HOME | USER | SHELL | TMPDIR | DOCKER_*) continue ;; esac
            unset "$k" 2>/dev/null || true
        done
        exec docker compose --project-directory "$DIR" --env-file "$ef" -f "$cf" "$@"
    )
}
dc() { compose_with "$DIR/docker-compose.yml" "$DIR/.env" "$@"; }

check_docker() {
    have docker || die "Docker is not installed. Get it from https://docs.docker.com/engine/install/ (Docker Desktop or OrbStack on a Mac), then run this again."
    if ! out=$(docker info --format '{{.Architecture}}' 2>&1); then
        case "$out" in
            *ermission*) die "This user may not use Docker. Run it with sudo, or join the docker group (sudo usermod -aG docker \$USER, then log in again)." ;;
            *) die "Docker is installed but its daemon does not answer: $out" ;;
        esac
    fi
    case "$out" in
        x86_64 | amd64 | aarch64 | arm64) ;;
        *) die "Telepy's images are built for amd64 and arm64; this Docker runs on $out." ;;
    esac
    cv=$(docker compose version --short 2>/dev/null) || die "The Docker Compose plugin is missing (\`docker compose\`). Install docker-compose-plugin, then run this again."
    cv=${cv#v}
    case "$cv" in
        1.* | 2.[0-9].* | 2.1[0-9].*) die "Docker Compose $cv is too old: Telepy needs 2.20 or newer." ;;
    esac
}
port_busy() { # <port>: something on this machine already listens there (best effort)
    if have ss; then
        ss -ltnH 2>/dev/null | awk '{ print $4 }' | grep -Eq "[:.]$1\$"
    elif have lsof; then
        lsof -nP -iTCP:"$1" -sTCP:LISTEN >/dev/null 2>&1
    elif have netstat; then
        netstat -an 2>/dev/null | grep -i listen | awk '{ print $4 }' | grep -Eq "[:.]$1\$"
    else
        return 1
    fi
}
wait_healthy() { # <container>
    i=0
    while [ "$i" -lt "$HEALTH_WAIT" ]; do
        s=$(docker inspect --format '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}' "$1" 2>/dev/null) || s=''
        case "$s" in
            healthy) return 0 ;;
            exited | dead) return 1 ;;
        esac
        sleep 3
        i=$((i + 3))
    done
    return 1
}
# Through Traefik, as a browser would: the API (backend) and the sign-in page (frontend). A healthy backend behind a
# Traefik without routes (its config not mounted) answers 404 to everything, so this is part of "running".
check_web() { # <port>
    have curl || return 0
    # The address the port is published on (127.0.0.1 when it is every interface), never through a proxy.
    ip=$(kv_get "$DIR/.env" WEB_BIND_IP)
    case "$ip" in '' | 0.0.0.0) ip=127.0.0.1 ;; esac
    i=0
    while [ "$i" -lt "$WEB_WAIT" ]; do
        if curl -fsS --noproxy '*' -o /dev/null --max-time 5 "http://$ip:$1/api/auth/setup-status" 2>/dev/null &&
            curl -fsS --noproxy '*' -o /dev/null --max-time 5 "http://$ip:$1/login" 2>/dev/null; then
            return 0
        fi
        sleep 3
        i=$((i + 3))
    done
    return 1
}

# ── one release ─────────────────────────────────────────────────────────────────────────────
# fetch_release <version> <into dir>: the bundle, checked against SHA256SUMS and its signature, unpacked in <dir>/bundle.
fetch_release() {
    base="$RELEASES_URL/download/v$1"
    step "Downloading Telepy $1"
    fetch "$base/$BUNDLE" "$2/$BUNDLE" || die "could not download $base/$BUNDLE"
    fetch "$base/SHA256SUMS" "$2/SHA256SUMS" || die "could not download $base/SHA256SUMS"
    if have ssh-keygen; then
        # A release without its signature is refused like a wrongly signed one: removing the .sig must not help.
        fetch "$base/SHA256SUMS.sig" "$2/SHA256SUMS.sig" || die "could not download $base/SHA256SUMS.sig"
        keys=${TELEPY_RELEASE_KEYS:-$RELEASE_KEYS}
        printf '%s\n' "$keys" | tr ';' '\n' | sed -n 's/^ *\(ssh-[^ ]* [^ ]*\).*/telepy \1/p' >"$2/allowed_signers"
        if ssh-keygen -Y verify -f "$2/allowed_signers" -I telepy -n telepy-release -s "$2/SHA256SUMS.sig" <"$2/SHA256SUMS" >/dev/null 2>"$2/verify.err"; then
            ok "SHA256SUMS is signed with Telepy's release key"
        elif grep -qi 'unknown option\|illegal option\|usage' "$2/verify.err"; then
            warn "this ssh-keygen is too old to check signatures (needs OpenSSH 8.1+); checking the checksum only"
        else
            die "SHA256SUMS of $1 is NOT signed with Telepy's release key: $(cat "$2/verify.err")"
        fi
    else
        warn "no ssh-keygen here: the release signature is not checked, only the checksum"
    fi
    want=$(awk -v f="$BUNDLE" '$2 == f || $2 == "*" f { print $1 }' "$2/SHA256SUMS" | head -n 1)
    [ -n "$want" ] || die "SHA256SUMS of $1 lists no $BUNDLE"
    got=$(sha256_of "$2/$BUNDLE")
    [ "$got" = "$want" ] || die "$BUNDLE does not match its checksum (expected $want, got $got)"
    ok "$BUNDLE matches its checksum"
    mkdir "$2/bundle"
    tar -xzf "$2/$BUNDLE" -C "$2/bundle" || die "could not unpack $BUNDLE"
    for f in VERSION docker-compose.yml .env.example src/configs/traefik/dynamic.yml; do
        [ -f "$2/bundle/$f" ] || die "$BUNDLE has no $f"
    done
    # The signed checksums cover the bundle's bytes, not its name: an older signed bundle served under a newer
    # version's address is caught here.
    [ "$(cat "$2/bundle/VERSION")" = "$1" ] || die "the bundle downloaded for $1 is Telepy $(cat "$2/bundle/VERSION")"
}
# The release's files that belong to the install; every other file in the directory is the server's own.
install_files() { # <bundle dir>
    for f in docker-compose.yml .env.example src/configs/traefik/dynamic.yml LICENSE NOTICE VERSION; do
        [ -f "$1/$f" ] || continue
        mkdir -p "$DIR/$(dirname "$f")" || die "cannot create $DIR/$(dirname "$f")"
        cp "$1/$f" "$DIR/$f.new" || die "cannot write $DIR/$f.new"
        mv "$DIR/$f.new" "$DIR/$f" || die "cannot write $DIR/$f"
    done
}

on_exit() {
    rm -rf "$TMP"
    # A new install that stopped before its marker was written leaves the folder as it found it (empty), so the
    # same command can start over.
    if [ -n "$CLEAN_NEW" ] && [ ! -f "$DIR/$MARKER" ]; then
        find "$DIR" -mindepth 1 -maxdepth 1 ! -name "$LOCKDIR" -exec rm -rf {} + 2>/dev/null || true
    fi
    if [ -n "$LOCKED" ]; then rmdir "$DIR/$LOCKDIR" 2>/dev/null || true; fi
}

lock() {
    mkdir "$DIR/$LOCKDIR" 2>/dev/null || die "another install.sh is running in $DIR (if none is, remove $DIR/$LOCKDIR)"
    LOCKED=1
}

# ── the administrator ───────────────────────────────────────────────────────────────────────
# Runs before anything is published (compose `run` publishes no port), so nobody can sign up first and become the
# admin. The setup link is a password: Docker does not log this container (`logging: none`), and the link goes to
# the terminal or a mode-600 file, never into ordinary output.
bootstrap_admin() { # <admin> <web base>
    printf 'services:\n  backend:\n    logging:\n      driver: none\n' >"$TMP/no-logs.yml"
    dc -f "$TMP/no-logs.yml" run --rm --no-deps -T backend migrate >/dev/null || die "preparing the database failed (see above)"
    if dc -f "$TMP/no-logs.yml" run --rm --no-deps -T backend create-user --admin --expires 24h -- "$1" >"$TMP/admin.out" 2>"$TMP/admin.err"; then
        :
    elif grep -q 'already exists' "$TMP/admin.err"; then
        # An earlier run created the account but stopped before its link was shown: a new link, same account.
        dc -f "$TMP/no-logs.yml" run --rm --no-deps -T backend reset-password --expires 24h -- "$1" >"$TMP/admin.out" 2>"$TMP/admin.err" ||
            die "the administrator '$1' exists but a new setup link could not be made: $(cat "$TMP/admin.err")"
    else
        die "creating the administrator failed: $(cat "$TMP/admin.err")"
    fi
    path=$(grep -Eo '/account-setup#[A-Za-z0-9_-]+' "$TMP/admin.out" | head -n 1)
    [ -n "$path" ] || die "the administrator was created but no setup link came back; get one with: cd $DIR && docker compose exec backend telepy-server reset-password $1"
    rm -f "$TMP/admin.out" "$TMP/admin.err"
    LINK="$2$path"
}
# Written beside the target and renamed into place, so an existing file's looser mode is not kept.
write_private() { # <file> <text>
    (umask 077 && printf '%s\n' "$2" >"$1.tmp.$$" && mv "$1.tmp.$$" "$1") || {
        rm -f "$1.tmp.$$"
        die "cannot write $1"
    }
}
show_link() { # <admin> <link file or empty>
    if [ -n "$2" ]; then
        write_private "$2" "$LINK"
        say "  1. The setup link of '$1' is in $2 (it works once, for 24 hours)."
    elif [ -n "$OUT_TTY" ]; then
        say "  1. Open this link within 24 hours and choose the password of '$1' (it works once):"
        printf '     %s%s%s\n' "$B" "$LINK" "$N" >/dev/tty
    else
        write_private "$DIR/admin-setup-link.txt" "$LINK"
        say "  1. No terminal to show it on: the setup link of '$1' is in $DIR/admin-setup-link.txt"
        say "     (it works once, for 24 hours; delete the file afterwards)."
    fi
    say "     Lost it? cd $DIR && docker compose exec backend telepy-server reset-password $1"
}

check_link_file() {
    [ -n "$LINK_FILE" ] || return 0
    if [ -e "$LINK_FILE" ] && [ ! -f "$LINK_FILE" ]; then die "--link-file: $LINK_FILE exists and is not a file"; fi
    parent=$(dirname "$LINK_FILE")
    [ "$parent" = "$DIR" ] || { [ -d "$parent" ] && [ -w "$parent" ]; } || die "--link-file: $parent is not a folder this user can write to"
}

# ── state that must be there once Telepy has run ───────────────────────────────────────────
check_state() {
    [ -f "$DIR/.env" ] && [ -f "$DIR/docker-compose.yml" ] || die "$DIR has $MARKER but no .env / docker-compose.yml; not touching it"
    if [ "$(marker_get phase)" = ready ]; then
        # A missing database would start an empty Telepy whose first sign-up becomes the admin; missing host keys
        # would make every device refuse the server. Neither is fixed by starting it.
        # The same for the generated SECRET_KEY: a new one leaves every stored secret unreadable.
        [ -s "$DIR/telepy-data/db.sqlite3" ] || die "$DIR/telepy-data/db.sqlite3 is missing or empty. Restore it from $DIR/backups (or your own backup) before starting Telepy."
        # The two the backend makes (keygen.rs); a missing one would be made again, under a new identity.
        for k in ssh_host_ed25519_key ssh_host_rsa_key; do
            [ -s "$DIR/ssh/ssh_host_keys/$k" ] || die "$DIR/ssh/ssh_host_keys/$k is missing: devices know this server by that key, and a new one would be made. Restore it from $DIR/backups first."
        done
        if [ -z "$(kv_get "$DIR/.env" SECRET_KEY)" ]; then
            [ -s "$DIR/telepy-data/secret_key" ] || die "$DIR/telepy-data/secret_key is missing: without it the stored secrets can't be read. Restore it from $DIR/backups first."
        fi
    fi
    check_common
}

# For every run on an existing folder, finished or not.
check_common() {
    is_token "$(kv_get "$DIR/.env" INTERNAL_API_TOKEN)" || die "INTERNAL_API_TOKEN in $DIR/.env is not 64 hex digits; set one (openssl rand -hex 32), then run this again"
    # Compose names containers by project: another install with the same name would be stopped and started by us.
    dirs=$(docker ps -a --filter "label=com.docker.compose.project=$(kv_get "$DIR/.env" COMPOSE_PROJECT_NAME)" \
        --format '{{.Label "com.docker.compose.project.working_dir"}}') || die "cannot list the containers (docker ps failed)"
    other=$(printf '%s\n' "$dirs" | grep -v '^$' | grep -vxF "$DIR" | head -n 1) || other=''
    [ -z "$other" ] || die "containers of the Compose project $(kv_get "$DIR/.env" COMPOSE_PROJECT_NAME) belong to $other, not $DIR. Give one of the two another COMPOSE_PROJECT_NAME / PROJECT_NAME."
}

# The address the administrator's link starts with, from .env as it is now.
web_base() {
    url=$(kv_get "$DIR/.env" PUBLIC_URL)
    port=$(kv_get "$DIR/.env" WEB_SERVER_PORT)
    host=$(kv_get "$DIR/.env" SERVER_DOMAIN)
    if [ -n "$url" ]; then
        printf '%s' "${url%/}"
    elif [ "$(kv_get "$DIR/.env" WEB_BIND_IP)" = 127.0.0.1 ] || [ "$host" = localhost ]; then
        printf 'http://localhost:%s' "$port"
    else
        printf 'http://%s:%s' "$host" "$port"
    fi
}

# ═══════════════════════════════════════════════════════════════════════════════════════════
main() {
    DOMAIN=${TELEPY_DOMAIN:-}
    SSH_DOMAIN=${TELEPY_SSH_DOMAIN:-}
    PUBLIC_URL=${TELEPY_PUBLIC_URL:-}
    DIR=${TELEPY_DIR:-}
    NAME=${TELEPY_NAME:-}
    WEB_PORT=${TELEPY_WEB_PORT:-}
    SSH_PORT=${TELEPY_SSH_PORT:-}
    LOCAL_ONLY=${TELEPY_LOCAL_ONLY:-}
    ADMIN=${TELEPY_ADMIN:-}
    LINK_FILE=${TELEPY_LINK_FILE:-}
    WANT_VERSION=${TELEPY_VERSION:-}
    UPGRADE=${TELEPY_UPGRADE:-}
    YES=${TELEPY_YES:-}
    while [ $# -gt 0 ]; do
        case "$1" in
            --domain | --ssh-domain | --public-url | --dir | --name | --web-port | --ssh-port | --admin | --link-file | --version)
                [ $# -ge 2 ] && [ -n "$2" ] || die "$1 needs a value (see --help)"
                opt=$1 val=$2
                shift
                ;;
            --*=*) opt=${1%%=*} val=${1#*=} ;;
            *) opt=$1 val='' ;;
        esac
        case "$opt" in
            --domain) DOMAIN=$val ;;
            --ssh-domain) SSH_DOMAIN=$val ;;
            --public-url) PUBLIC_URL=$val ;;
            --dir) DIR=$val ;;
            --name) NAME=$val ;;
            --web-port) WEB_PORT=$val ;;
            --ssh-port) SSH_PORT=$val ;;
            --admin) ADMIN=$val ;;
            --link-file) LINK_FILE=$val ;;
            --version) WANT_VERSION=$val ;;
            --local-only) LOCAL_ONLY=1 ;;
            --upgrade) UPGRADE=1 ;;
            -y | --yes) YES=1 ;;
            -h | --help)
                usage
                exit 0
                ;;
            *) die "unknown option: $1 (see --help)" ;;
        esac
        shift
    done

    TTY='' OUT_TTY=''
    if (: >/dev/tty) 2>/dev/null; then OUT_TTY=1; fi
    if [ -z "$YES" ] && (: </dev/tty) 2>/dev/null; then TTY=/dev/tty; fi

    umask 077
    [ -n "$DIR" ] || DIR="${HOME:?HOME is not set; pass --dir}/telepy"
    case "$DIR" in /*) ;; *) DIR="$(pwd)/$DIR" ;; esac
    # One spelling of the folder (no ./, .., //), as Compose records it in its containers' labels.
    if [ -d "$DIR" ]; then DIR=$(cd "$DIR" && pwd) || die "cannot open $DIR"; else DIR=${DIR%/}; fi
    case "$LINK_FILE" in '' | /*) ;; *) LINK_FILE="$(pwd)/$LINK_FILE" ;; esac
    if [ -n "$WANT_VERSION" ]; then
        WANT_VERSION=${WANT_VERSION#v}
        is_version "$WANT_VERSION" || die "--version takes a release number like 2.41.0"
    fi
    if [ "$STAMPED_VERSION" != "@TELEPY_VERSION@" ]; then DEFAULT_VERSION=$STAMPED_VERSION; else DEFAULT_VERSION=''; fi

    TMP=$(mktemp -d 2>/dev/null || mktemp -d -t telepy) || die "cannot make a temporary directory"
    LOCKED=''
    CLEAN_NEW=''
    trap on_exit EXIT
    trap 'exit 130' INT TERM HUP

    check_docker

    if [ -f "$DIR/$MARKER" ]; then
        existing
    else
        new_install
    fi
}

# ════ a new install ══════════════════════════════════════════════════════════════════════════
new_install() {
    truthy "$UPGRADE" && die "there is no Telepy installed in $DIR to upgrade (pass --dir where it is)"
    if [ -d "$DIR" ] && [ -n "$(ls -A "$DIR" 2>/dev/null)" ]; then
        if [ -f "$DIR/docker-compose.yml" ] && [ -f "$DIR/.env" ]; then
            die "$DIR holds a Telepy that was not set up by this installer (a git checkout?). Keep running it from source (git pull && docker compose up -d --build), or pick another --dir."
        fi
        die "$DIR is not empty; pass --dir with an empty or new directory"
    fi

    NAME=${NAME:-main}
    ADMIN=${ADMIN:-admin}
    WEB_PORT=${WEB_PORT:-8787}
    SSH_PORT=${SSH_PORT:-24242}
    is_name "$NAME" || die "--name takes lowercase letters, digits, - and _ (at most 32, starting with a letter or digit)"
    is_port "$WEB_PORT" || die "--web-port takes a port number (1–65535)"
    is_port "$SSH_PORT" || die "--ssh-port takes a port number (1–65535)"
    [ "$WEB_PORT" != "$SSH_PORT" ] || die "the web port and the SSH port must differ"
    is_user "$ADMIN" || die "--admin takes letters, digits and . @ + - _ (not starting with -)"
    [ -z "$SSH_DOMAIN" ] || is_host "$SSH_DOMAIN" || die "--ssh-domain takes a host name or an IPv4 address"
    PUBLIC_URL=${PUBLIC_URL%/}
    [ -z "$PUBLIC_URL" ] || is_url "$PUBLIC_URL" || die "--public-url takes an address like https://telepy.example.com (no path)"
    check_link_file

    if [ -z "$DOMAIN" ]; then
        # The name ends up in every device's SSH settings and pinned host key, so it is never guessed silently.
        [ -n "$TTY" ] || die "Tell the installer this server's name: add --domain <name> (… | sh -s -- --domain telepy.example.com). For a trial on this machine only: --domain localhost"
        guess=$(hostname -f 2>/dev/null || hostname 2>/dev/null || true)
        case "$guess" in *.*) ;; *) guess='' ;; esac
        say "Devices and laptops will reach this server by a name or IPv4 address. It is written into their SSH"
        say "settings, so pick one that will stay: a DNS name that points here is best (localhost = a trial on this machine)."
        if [ -n "$guess" ]; then
            DOMAIN=$(ask "Server name [$guess]") || die "no answer; nothing was changed"
            DOMAIN=${DOMAIN:-$guess}
        else
            DOMAIN=$(ask "Server name") || die "no answer; nothing was changed"
        fi
    fi
    is_host "$DOMAIN" || die "'$DOMAIN' is not a host name or an IPv4 address"

    VERSION=$WANT_VERSION
    [ -n "$VERSION" ] || VERSION=$DEFAULT_VERSION
    if [ -z "$VERSION" ]; then
        VERSION=$(latest_version) || die "could not find the newest release at $RELEASES_URL/latest"
    fi

    for c in "telepy-web-$NAME" "telepy-traefik-$NAME"; do
        if docker inspect "$c" >/dev/null 2>&1; then
            die "a container named $c already exists (another Telepy on this host?). Pass --name <other> for a second one."
        fi
    done
    for p in "$WEB_PORT" "$SSH_PORT"; do
        if port_busy "$p"; then die "port $p is already in use on this machine; pick another with --web-port / --ssh-port"; fi
    done

    if [ -n "$PUBLIC_URL" ]; then
        WEB_BASE=$PUBLIC_URL
    elif truthy "${LOCAL_ONLY:-0}" || [ "$DOMAIN" = localhost ]; then
        WEB_BASE="http://localhost:$WEB_PORT"
    else
        WEB_BASE="http://$DOMAIN:$WEB_PORT"
    fi
    say ""
    say "${B}Telepy $VERSION${N} will be installed in ${B}$DIR${N}"
    if truthy "${LOCAL_ONLY:-0}"; then say "  web page   $WEB_BASE (this machine only)"; else say "  web page   $WEB_BASE"; fi
    say "  devices    ${SSH_DOMAIN:-$DOMAIN}:$SSH_PORT"
    say "  admin      $ADMIN"
    confirm "Go ahead?" || die "nothing was changed"

    token=$(random_hex)
    is_token "$token" || die "could not read 32 random bytes (needs openssl, or od with /dev/urandom)"
    fetch_release "$VERSION" "$TMP"
    mkdir -p "$DIR" || die "cannot create $DIR"
    lock
    # Checked again under the lock: another run may have filled the directory meanwhile.
    [ "$(ls -A "$DIR")" = "$LOCKDIR" ] || die "$DIR filled up while this ran; not touching it"
    CLEAN_NEW=1
    install_files "$TMP/bundle"
    cp "$DIR/.env.example" "$DIR/.env.new" || die "cannot write $DIR/.env.new"
    kv_set "$DIR/.env.new" PROJECT_NAME "$NAME"
    kv_set "$DIR/.env.new" COMPOSE_PROJECT_NAME "telepy-$NAME"
    kv_set "$DIR/.env.new" SERVER_DOMAIN "$DOMAIN"
    kv_set "$DIR/.env.new" SSH_SERVER_DOMAIN "$SSH_DOMAIN"
    kv_set "$DIR/.env.new" PUBLIC_URL "$PUBLIC_URL"
    kv_set "$DIR/.env.new" WEB_SERVER_PORT "$WEB_PORT"
    if truthy "${LOCAL_ONLY:-0}"; then kv_set "$DIR/.env.new" WEB_BIND_IP 127.0.0.1; fi
    kv_set "$DIR/.env.new" REVERSE_SERVER_SSH_PORT "$SSH_PORT"
    kv_set "$DIR/.env.new" SOCIAL_GOOGLE_CLIENT_ID ''
    kv_set "$DIR/.env.new" INTERNAL_API_TOKEN "$token"
    kv_set "$DIR/.env.new" TELEPY_IMAGE_PREFIX "$DEFAULT_IMAGE_PREFIX"
    kv_set "$DIR/.env.new" TELEPY_VERSION "$VERSION"
    mv "$DIR/.env.new" "$DIR/.env" || die "cannot write $DIR/.env"
    # Owned by this user, closed to others; the containers (root) write inside.
    mkdir -p "$DIR/telepy-data" "$DIR/telepy-logs/backend" "$DIR/ssh/ssh_host_keys" "$DIR/backups" || die "cannot create the data folders in $DIR"
    marker_set version "$VERSION" phase prepared admin "$ADMIN"
    CLEAN_NEW=''
    finish_install
}

# The rest of a new install; an install that stopped halfway resumes here.
finish_install() {
    VERSION=$(kv_get "$DIR/.env" TELEPY_VERSION)
    NAME=$(kv_get "$DIR/.env" PROJECT_NAME)
    NAME=${NAME:-main}
    ADMIN=$(marker_get admin)
    is_user "$ADMIN" || die "$DIR/$MARKER names no usable administrator; move the folder away and install again"
    # From .env as it is now: a port or name changed there before this retry is the one that counts.
    WEB_BASE=$(web_base)
    check_link_file
    check_common

    step "Pulling the images (the first time takes a few minutes)"
    dc pull || die "pulling the images failed (see above). Run the same command again to continue; $DIR is kept."

    # Until the install is finished, every run makes the administrator's link again (create-user, or a new link
    # for the account an interrupted run created): a link that was never shown is no use to anyone.
    step "Preparing the database and the administrator '$ADMIN'"
    bootstrap_admin "$ADMIN" "$WEB_BASE"

    step "Starting Telepy"
    dc up -d --no-build || die "starting failed (see above). Fix it, then run the same command again."
    wait_healthy "telepy-web-$NAME" || die "the backend did not become healthy within ${HEALTH_WAIT}s; see: cd $DIR && docker compose logs backend"
    check_web "$(kv_get "$DIR/.env" WEB_SERVER_PORT)" ||
        die "http://127.0.0.1:$(kv_get "$DIR/.env" WEB_SERVER_PORT) does not answer through Traefik; see: cd $DIR && docker compose logs traefik frontend. Run the same command again once it is fixed."
    doctor_report

    say ""
    ok "${B}Telepy $VERSION is running${N} in $DIR"
    say ""
    show_link "$ADMIN" "$LINK_FILE"
    domain=$(kv_get "$DIR/.env" SERVER_DOMAIN)
    ssh_domain=$(kv_get "$DIR/.env" SSH_SERVER_DOMAIN)
    port=$(kv_get "$DIR/.env" WEB_SERVER_PORT)
    say "  2. Devices connect to ${ssh_domain:-$domain}:$(kv_get "$DIR/.env" REVERSE_SERVER_SSH_PORT) — let that port through your firewall."
    case "$WEB_BASE" in
        http://localhost:*)
            if [ "$(kv_get "$DIR/.env" WEB_BIND_IP)" = 127.0.0.1 ]; then
                say "  3. The page is published on this machine only: put an HTTPS proxy on this host in front of port $port (docs/install.md)."
            else
                say "  3. Named localhost, so devices elsewhere can't reach it: for real use, install with a name they can reach."
            fi
            ;;
        https://*) say "  3. Point your HTTPS proxy at port $port and list its address in TRUSTED_PROXY_IPS in $DIR/.env." ;;
        *)
            say "  3. The page is plain HTTP: a password typed into it crosses the network readable. To set the password from"
            say "     another machine, go through SSH: ssh -L $port:127.0.0.1:$port <you>@$domain, then open the link with"
            say "     http://localhost:$port. Add devices from the real address, though: Telepy writes the address you opened"
            say "     the page with into their settings. For everyday use put an HTTPS proxy in front (docs/install.md)."
            ;;
    esac
    say ""
    say "${D}Logs: cd $DIR && docker compose logs -f backend${N}"
    say "${D}Upgrade: $UPGRADE_CMD$([ "$DIR" = "${HOME:-}/telepy" ] || printf ' --dir %s' "$DIR")${N}"
    # Finished only now that the link has been shown: a run stopped before this makes a new link next time.
    marker_set phase ready
}

doctor_report() {
    if dc exec -T backend telepy-server doctor >"$TMP/doctor.txt" 2>&1; then
        # Warnings (a companion service still starting) don't fail doctor; show those lines and the count.
        grep -E '^ *! |[0-9]+ ok, ' "$TMP/doctor.txt" | sed 's/^ */  /' >&2 || true
        ok "telepy-server doctor: nothing is broken (all of it: cd $DIR && docker compose exec backend telepy-server doctor)"
    else
        cat "$TMP/doctor.txt" >&2
        warn "doctor reports a problem above. Telepy runs; Admin → Server health shows the same checks."
    fi
}

# ════ an existing install ════════════════════════════════════════════════════════════════════
existing() {
    lock
    phase=$(marker_get phase)
    case "$phase" in prepared | ready) ;; *) die "$DIR/$MARKER has an unknown phase '$phase'; not touching it" ;; esac
    if [ "$phase" != ready ]; then
        # A new install that stopped halfway (a pull timed out, a port was taken…): the same command continues it.
        [ -f "$DIR/.env" ] || die "$DIR/$MARKER is there but .env is not; move the directory away and install again"
        say "Continuing the install in $DIR that stopped before it finished."
        finish_install
        return
    fi
    check_state

    CURRENT=$(marker_get version)
    NAME_FLAG=$NAME
    NAME=$(kv_get "$DIR/.env" PROJECT_NAME)
    NAME=${NAME:-main}
    for opt in DOMAIN SSH_DOMAIN PUBLIC_URL WEB_PORT SSH_PORT LOCAL_ONLY NAME_FLAG; do
        eval "v=\${$opt:-}"
        # shellcheck disable=SC2154
        [ -z "$v" ] || warn "--$(echo "$opt" | tr 'A-Z_' 'a-z-') is ignored for an existing install: change it in $DIR/.env, then run: docker compose up -d"
    done

    pending=$(marker_get upgrading_to)
    running=$(kv_get "$DIR/.env" TELEPY_VERSION)
    # The marker says which version the data belongs to; .env must not start another one on it (a restored .env of
    # an older release would run old code on a migrated database).
    if [ -z "$pending" ]; then
        [ "$running" = "$CURRENT" ] || die "$DIR/.env asks for Telepy $running but this install is at $CURRENT. Set TELEPY_VERSION=$CURRENT in .env (or restore the matching backup), then run this again."
    else
        [ "$running" = "$CURRENT" ] || [ "$running" = "$pending" ] || die "$DIR/.env asks for Telepy $running during an upgrade from $CURRENT to $pending; set TELEPY_VERSION back to one of them"
        backup=$(marker_get backup)
        [ -n "$backup" ] && [ -s "$DIR/$backup" ] || die "the upgrade to $pending stopped halfway and its backup $DIR/$backup is gone. Put it back first: a new backup now would hold the half-upgraded data, not $CURRENT's."
    fi
    TARGET=$WANT_VERSION
    if [ -n "$pending" ]; then
        [ -z "$TARGET" ] || [ "$TARGET" = "$pending" ] || die "an upgrade to $pending stopped halfway; finish it first (run this again without --version)"
        TARGET=$pending
        say "Continuing the upgrade to $pending that stopped before it finished."
    elif [ -z "$TARGET" ] && truthy "$UPGRADE"; then
        TARGET=$DEFAULT_VERSION
        if [ -z "$TARGET" ]; then
            TARGET=$(latest_version) || die "could not find the newest release at $RELEASES_URL/latest"
        fi
    fi
    [ -n "$TARGET" ] || TARGET=$CURRENT

    if [ "$TARGET" = "$CURRENT" ]; then
        step "Telepy $CURRENT is installed in $DIR; making sure it runs"
        dc up -d --no-build || die "starting failed (see above)"
        wait_healthy "telepy-web-$NAME" || die "the backend is not healthy; see: cd $DIR && docker compose logs backend"
        ok "Telepy $CURRENT is running. A newer release: $UPGRADE_CMD$([ "$DIR" = "${HOME:-}/telepy" ] || printf ' --dir %s' "$DIR")"
        return
    fi
    older "$TARGET" "$CURRENT" && die "$TARGET is older than the installed $CURRENT. Going back is not supported (database changes are one-way); restore a backup from $DIR/backups instead."
    upgrade
}

upgrade() {
    say "${B}Upgrading Telepy $CURRENT → $TARGET${N} in $DIR"
    fetch_release "$TARGET" "$TMP"

    # The new images first, while the old version still runs: a failed pull changes nothing.
    cp "$DIR/.env" "$TMP/env.next"
    kv_set "$TMP/env.next" TELEPY_VERSION "$TARGET"
    step "Pulling the images of $TARGET (Telepy $CURRENT keeps running)"
    compose_with "$TMP/bundle/docker-compose.yml" "$TMP/env.next" pull || die "pulling the images of $TARGET failed; nothing was changed"

    backup=$(marker_get backup)
    if [ -z "$backup" ]; then
        # The backup is made by the server image already on this machine (the data and keys belong to root and are
        # mode 600 on Linux); `--pull never`, so nothing is downloaded while Telepy is stopped.
        prefix=$(kv_get "$DIR/.env" TELEPY_IMAGE_PREFIX)
        helper="${prefix:-$DEFAULT_IMAGE_PREFIX}server:$CURRENT"
        if ! docker image inspect "$helper" >/dev/null 2>&1; then
            helper="${prefix:-$DEFAULT_IMAGE_PREFIX}server:$TARGET"
            docker image inspect "$helper" >/dev/null 2>&1 || die "no server image on this machine to make the backup with; nothing was changed"
        fi

        mkdir -p "$DIR/backups" || die "cannot create $DIR/backups; nothing was changed"
        step "Stopping Telepy $CURRENT"
        dc stop || die "stopping Telepy failed (see above)"
        step "Backing up the data, keys and settings"
        backup="backups/telepy-$CURRENT-$(date -u +%Y%m%d-%H%M%S).tar.gz"
        set -- telepy-data ssh/ssh_host_keys .env "$MARKER"
        for f in docker-compose.yml src/configs/traefik/dynamic.yml .env.example VERSION LICENSE NOTICE telepy-logs/backend/audit-anchors.log; do
            [ ! -f "$DIR/$f" ] || set -- "$@" "$f"
        done
        if ! docker run --rm --pull never --network none --entrypoint sh \
            -v "$DIR:/telepy:ro" -v "$DIR/backups:/out" -w /telepy "$helper" \
            -c 'umask 077 && f="/out/${0#backups/}" && tar -czf "$f.part" "$@" && tar -tzf "$f.part" >/dev/null && mv "$f.part" "$f"' \
            "$backup" "$@"; then
            if dc up -d --no-build; then
                die "the backup failed, so nothing was changed and Telepy $CURRENT was started again. Free some disk space, then retry."
            fi
            die "the backup failed and Telepy $CURRENT did not start again (see above). Nothing was changed: cd $DIR && docker compose up -d"
        fi
        set --
        # Marked only now, so the marker inside the backup is the one of $CURRENT as it was. From here on a run
        # that stops halfway is continued by the next one, with this backup.
        marker_set upgrading_to "$TARGET" backup "$backup"
        ok "Backup: $DIR/$backup"
    else
        dc stop || true
        say "  (the backup of $CURRENT made by the stopped run is kept: $DIR/$backup)"
    fi

    install_files "$TMP/bundle"
    cp "$DIR/.env" "$DIR/.env.new" || die "cannot write $DIR/.env.new"
    kv_set "$DIR/.env.new" TELEPY_VERSION "$TARGET"
    # Variables new in this release go in commented out, so nothing changes until someone sets one (a value would
    # lock the matching field under Site settings → Server).
    added=''
    for k in $(env_keys "$DIR/.env.example"); do
        if ! grep -Eq "^#? ?$k=" "$DIR/.env.new"; then
            [ -n "$added" ] || printf '\n# ── New in %s (commented out = the default; see .env.example) ──\n' "$TARGET" >>"$DIR/.env.new"
            printf '# %s=\n' "$k" >>"$DIR/.env.new"
            added="$added $k"
        fi
    done
    mv "$DIR/.env.new" "$DIR/.env" || die "cannot write $DIR/.env"
    [ -z "$added" ] || say "  New settings in .env (commented out):$added"

    step "Starting Telepy $TARGET"
    if ! dc up -d --no-build --remove-orphans || ! wait_healthy "telepy-web-$NAME"; then
        die "Telepy $TARGET did not come up healthy. See: cd $DIR && docker compose logs backend
  Running this again retries the start. To go back to $CURRENT instead, restore $DIR/$backup
  as docs/install.md (\"Going back\") describes."
    fi
    check_web "$(kv_get "$DIR/.env" WEB_SERVER_PORT)" ||
        die "Telepy $TARGET runs but http://127.0.0.1:$(kv_get "$DIR/.env" WEB_SERVER_PORT) does not answer through Traefik; see: cd $DIR && docker compose logs traefik frontend. Running this again retries."
    marker_set version "$TARGET" upgrading_to '' backup '' last_backup "$backup"
    doctor_report
    say ""
    ok "${B}Telepy $TARGET is running.${N} The backup of $CURRENT: $DIR/$backup"
}

main "$@" </dev/null
