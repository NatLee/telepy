#!/bin/sh
# Telepy: join this machine as a device with one command.
#
#   curl -fsSL ${server_url}/api/join/install.sh | sudo sh -s -- --token TOKEN
#
# What it does, in order (every step prints what it found and why it chose what it chose):
#   1. looks at what this machine has: shell, HTTP tool, SSH client (OpenSSH, Telepy's built-in one, or Dropbear's dbclient), the SSH
#      server that listens on the SSH port, the key tool, and the service manager (procd / systemd / launchd)
#   2. reads this machine's SSH host key and checks it with a strict handshake (never trusted just because a
#      file exists; never with host-key checking turned off)
#   3. checks that the Telepy gateway answers, pins its host key, and tests whether SSH keepalives work on this
#      build (some OpenWrt builds time out as soon as ServerAliveInterval is set) — all before the token is used
#   4. creates the tunnel key (~/.ssh/telepy_tunnel_ed25519, or a Dropbear-format key for dbclient) if none
#   5. registers this machine with Telepy using the one-time token
#   6. adds Telepy's service key where THIS SSH server reads keys (append only, once)
#   7. installs the reverse tunnel as a service: procd (OpenWrt), systemd, launchd, else a background loop
#   8. waits until Telepy has logged in through the tunnel once, and reports five separate states:
#      files installed / starts at boot / process running / tunnel connected / login verified
#
# Everything it installs is named after a random install id that Telepy records on the tunnel (telepy-<id>,
# com.telepy.tunnel.<id>, ~/.ssh/telepy-<id>.*): no user, server or tunnel name, and Telepy knows what to clean up.
# Every value of the install is in one file, ~/.ssh/telepy-<id>.install, which the tunnel's launcher next to it
# (telepy-<id>.sh) reads; the service only starts the launcher. `sh telepy-<id>.sh uninstall` removes it all again.
#
# The built-in client: without a real OpenSSH client (stock OpenWrt only has Dropbear's dbclient, with its own key
# format and a shared known_hosts; some boxes have no SSH client at all) the tunnel is run by telepy-carrier itself
# (`telepy-carrier tunnel`), downloaded from Telepy for this CPU and checked against its sha256. It speaks SSH to the
# gateway, pins the gateway's host keys like ssh would, keeps the link alive itself, and forwards Telepy's connections
# to this machine's SSH server. Its key is made by ssh-keygen when there is one, else by `telepy-carrier keygen`.
#
# Options:
#   --token TOKEN            join token from Telepy (required unless --check; single use, expires after 30 minutes)
#   --token-file FILE        read the token from FILE instead, which is removed once read
#   --check                  preflight only: detect, check the SSH server and the gateway, print a report; uses no token
#   --yes                    install what is missing without asking (today: an SSH server when none answers); without it
#                            the script says what is missing, why and the exact commands, and asks on the terminal —
#                            with no terminal to ask it stops with those commands and installs nothing
#   --user NAME              account Telepy logs in to (default: the user who ran sudo, else the current user)
#   --ssh-port PORT          port of this machine's SSH server (default: detected, else 22)
#   --ssh-host ADDR          address the SSH server listens on (default: detected; 127.0.0.1 when it listens everywhere)
#   --authorized-keys PATH   where this SSH server reads this account's keys (default: resolved from the server)
#   --client openssh|builtin|dbclient  which SSH client runs the tunnel (default: OpenSSH when it is really OpenSSH, else
#                            the built-in client of telepy-carrier when Telepy has one for this CPU, else dbclient;
#                            on OpenWrt an OpenSSH that is only a package gives way to the built-in client)
#   --service procd|systemd|launchd|loop  how the tunnel is kept running (default: what the machine has)
#   --service docker|compose the tunnel in a container that Docker keeps running (compose: from a compose file it writes)
#   --name NAME              tunnel name (default: the name set in Telepy, else this machine's hostname)
#   --compat-no-server-alive use TCP keepalive instead of SSH ServerAlive (see --check; applied automatically
#                            only when the probe shows ServerAlive times out during the key exchange)
#   --no-compat              never switch to the compat mode automatically
#   --no-service             same as --service loop
#   --auto                   the default: the SSH port first, the web port (WebSocket) whenever that is blocked,
#                            decided on every connection; without a carrier the tunnel uses the SSH port only
#   --via-ssh                the SSH port only
#   --via-web                the web port only: the tunnel inside a WebSocket (networks that only let 443 out)
#   --ssh-dir DIR            where the tunnel key, known_hosts, settings and launcher go (default: ~/.ssh)
#
# Without sudo the tunnel runs as a user service (systemd --user / LaunchAgent), which may stop when you log out.
# Runs on POSIX sh, BusyBox ash included (no bash, GNU tools, python or curl assumed; wget / uclient-fetch work).
set -eu
# BSD grep (macOS) honours GREP_OPTIONS from the environment (-m1 drops lines, --color=always adds escapes).
unset GREP_OPTIONS 2>/dev/null || true

TELEPY_URL='${server_url}'

# A terminal that is gone, or a pipe nobody reads any more (| tee), cannot be written to; that must not end the run (see
# the hangup in main). In a shell of its own, so no program started here inherits the ignored signal.
put() { ( trap '' PIPE; printf "$@" ) 2>/dev/null || :; }
say() { put '%s\n' "$*"; }
step() { put '\n==> %s\n' "$*"; }
note() { put '    %s\n' "$*"; }
warn() { put 'warning: %s\n' "$*" >&2 || :; }
die() { put 'error: %s\n' "$*" >&2 || :; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }
# Is ssh-keygen really OpenSSH's? On OpenWrt 25.12 the name is a link to Dropbear, which takes the same options and
# writes a Dropbear-format key that neither OpenSSH nor the built-in client reads. Told by its usage text: only
# OpenSSH's has -N (an unknown option prints it and does nothing else). Asked once, kept in OSSH_KEYGEN.
OSSH_KEYGEN=""
openssh_keygen() {
    if [ -z "$OSSH_KEYGEN" ]; then
        OSSH_KEYGEN=no
        if have ssh-keygen && ssh-keygen '-?' </dev/null 2>&1 | grep -q -- '-N'; then OSSH_KEYGEN=yes; fi
    fi
    [ "$OSSH_KEYGEN" = yes ]
}

# One loopback login as $TARGET_USER with only this key ($1; $2 = openssh | openssh-none | dbclient); 0 = it got in.
auth_login_with() {
    case "$2" in
        # ssh exits 255 for its own failures (a refused login among them); anything else came from the device.
        openssh) if "$OSSH_BIN" -F /dev/null -i "$1" -o IdentitiesOnly=yes -o BatchMode=yes -o PreferredAuthentications=publickey \
                -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -p "$SSH_PORT" "$TARGET_USER@$SSH_HOST" true </dev/null >/dev/null 2>&1
            then return 0; else [ "$?" -ne 255 ]; fi ;;
        # Without any key: OpenSSH counts a key it refuses as a failed login (5 s of refusing this address, against 1 s).
        openssh-none) if "$OSSH_BIN" -F /dev/null -o BatchMode=yes -o PreferredAuthentications=none -o PubkeyAuthentication=no \
                -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -p "$SSH_PORT" "$TARGET_USER@$SSH_HOST" true </dev/null >/dev/null 2>&1
            then return 0; else [ "$?" -ne 255 ]; fi ;;
        # A random password, never typed: dbclient never prompts. HOME points at the key's temporary directory, so the
        # known_hosts dbclient writes goes away with it.
        dbclient) HOME=$(dirname "$1") DROPBEAR_PASSWORD="telepy-$(date +%s)-no-password" "$DB_BIN" -y -i "$1" -p "$SSH_PORT" "$TARGET_USER@$SSH_HOST" true </dev/null >/dev/null 2>&1 ;;
        *) return 1 ;;
    esac
}

# The file the key is in at the moment ($f, while t_in=1): taken out there and then, also when the run is interrupted.
drop_test_key() {
    [ "${t_in:-0}" -eq 1 ] || return 0
    t_in=0
    # Take the line out again: the copy is written back only when it is exactly that line shorter.
    n=$(grep -cF "$t_mark" "$f" 2>/dev/null || true); [ -n "$n" ] || n=0
    if [ "$n" -gt 0 ]; then
        grep -vF "$t_mark" "$f" > "$t_dir/copy" 2>/dev/null || true
        if [ "$(wc -l < "$t_dir/copy")" -eq "$(( $(wc -l < "$f") - n ))" ] && ! grep -qF "$t_mark" "$t_dir/copy"; then
            cat "$t_dir/copy" > "$f"
        else
            warn "could not take the throwaway key back out of $f; remove the line ending in $t_mark by hand"
        fi
    fi
    [ "$t_new" -eq 1 ] && ! grep -q '[^[:space:]]' "$f" 2>/dev/null && rm -f "$f"
    return 0
}
# Which file this SSH server reads for $TARGET_USER, found by a login: a throwaway key goes into each of
# $AUTH_CANDIDATES in turn (only where the directory exists, or ~/.ssh), a loopback login with only that key is tried,
# and the line is taken out again. The first file that works becomes $AUTH_KEYS. Needs an OpenSSH client with
# ssh-keygen, or dbclient with dropbearkey; otherwise it says why in $AUTH_TEST_WHY and returns 1.
find_auth_keys() {
    AUTH_TEST_WHY=""
    t_dir="$TMP/auth-test"
    mkdir -p "$t_dir" && chmod 700 "$t_dir" || { AUTH_TEST_WHY="no temporary directory"; return 1; }
    t_key="$t_dir/key"; t_pub=""; t_how=""
    if [ -n "$OSSH_BIN" ] && openssh_keygen && ssh-keygen -q -t ed25519 -N '' -f "$t_key" >/dev/null 2>&1; then
        t_pub=$(cut -d' ' -f1,2 "$t_key.pub"); t_how=openssh
    elif [ -n "$DB_BIN" ] && have dropbearkey && dropbearkey -t ed25519 -f "$t_key" >/dev/null 2>&1; then
        t_pub=$(dropbearkey -y -f "$t_key" 2>/dev/null | grep '^ssh-' | head -n 1 | cut -d' ' -f1,2); t_how=dbclient
    fi
    if [ -z "$t_pub" ]; then
        rm -rf "$t_dir"; AUTH_TEST_WHY="no ssh client with a key tool to log in with"; return 1
    fi
    t_mark="telepy-join-locate-$(date +%s)"
    # The control: with the key in no file yet, the login must fail. If it works anyway (an account without a
    # password, a server that lets anyone in), a login cannot tell the files apart.
    t_none=$t_how; [ "$t_how" != openssh ] || t_none=openssh-none
    if auth_login_with "$t_key" "$t_none"; then
        rm -rf "$t_dir"; AUTH_TEST_WHY="this server lets the login in without the key (an account without a password?), so a login cannot tell the files apart"; return 1
    fi
    t_tried=""
    for f in $AUTH_CANDIDATES; do
        d=$(dirname "$f")
        [ -d "$d" ] || [ "$d" = "$SSH_DIR" ] || continue
        t_new=0; [ -e "$f" ] || t_new=1
        if [ "$d" = "$SSH_DIR" ] && [ ! -d "$d" ]; then
            { mkdir -p "$d" && chmod 700 "$d"; } 2>/dev/null || continue
            [ "$IS_ROOT" -eq 1 ] && chown "$TARGET_USER:$TARGET_GROUP" "$d" 2>/dev/null
        fi
        if [ "$t_new" -eq 1 ]; then
            ( umask 077; : > "$f" ) 2>/dev/null || continue
            case "$f" in "$TARGET_HOME"/*) [ "$IS_ROOT" -eq 1 ] && chown "$TARGET_USER:$TARGET_GROUP" "$f" 2>/dev/null ;; esac
        elif [ -n "$(tail -c 1 "$f" 2>/dev/null)" ]; then
            printf '\n' >> "$f" 2>/dev/null || continue
        fi
        t_in=1
        printf '%s %s\n' "$t_pub" "$t_mark" >> "$f" 2>/dev/null || { drop_test_key; continue; }
        t_tried="$t_tried $f"
        t_ok=0
        auth_login_with "$t_key" "$t_how" && t_ok=1
        drop_test_key
        if [ "$t_ok" -eq 1 ]; then
            AUTH_KEYS=$f; rm -rf "$t_dir"; return 0
        fi
    done
    rm -rf "$t_dir"
    AUTH_TEST_WHY="a login with a throwaway key worked through none of:${t_tried:- (nothing could be written)}"
    return 1
}

usage() {
    cat <<'USAGE'
Join this machine to Telepy as a device.

  curl -fsSL <telepy>/api/join/install.sh | sudo sh -s -- --token TOKEN [options]
  curl -fsSL <telepy>/api/join/install.sh -o telepy-join.sh && sh telepy-join.sh --check

  --token TOKEN           join token from Telepy (required unless --check; single use)
  --token-file FILE       read the token from FILE instead (removed once read)
  --check                 preflight only (no token used): what this machine has, SSH server, gateway, keepalive
  --yes                   when something is missing that Telepy can install (an SSH server), install it without
                          asking; without --yes the script asks on the terminal, and stops when there is none
  --user NAME             account Telepy logs in to (default: the user who ran sudo, else the current user)
  --ssh-port PORT         port of this machine's SSH server (default: detected, else 22)
  --ssh-host ADDR         address the SSH server listens on (default: detected)
  --authorized-keys PATH  where this SSH server reads this account's keys (default: resolved from the server)
  --client openssh|builtin|dbclient SSH client for the tunnel (default: OpenSSH if real, else the built-in one of
                          telepy-carrier when Telepy has it for this CPU, else dbclient)
  --service procd|systemd|launchd|loop  how the tunnel is kept running (default: detected)
  --service docker|compose  the tunnel in a container that Docker keeps running (compose: from a compose file it writes)
  --name NAME             tunnel name (default: the name set in Telepy, else this machine's hostname)
  --compat-no-server-alive          TCP keepalive instead of SSH ServerAlive (see --check)
  --no-compat             never switch to the compat mode automatically
  --no-service            same as --service loop
  --auto                  the default: the SSH port first, the web port when it is blocked (with a carrier; without one the SSH port only)
  --via-ssh               the SSH port only
  --via-web               the web port only: the tunnel inside a WebSocket (needs a carrier, see --carrier)
  --carrier auto|binary|python      the web-port carrier: auto (default) = the prebuilt telepy-carrier for this machine,
                          downloaded from Telepy and checked against its sha256, else python3 with telepy-ws.py
  --ssh-dir DIR           where the key, known_hosts, settings and launcher go (default: ~/.ssh)
USAGE
}

# --- small helpers --------------------------------------------------------------------------------
# Run a command with a time limit. `timeout` exists on most Linux but not on stock OpenWrt or macOS, so the
# fallback is a watchdog; its own output is closed, else a $(...) around this would wait for the watchdog.
with_timeout() {
    wt_secs=$1; shift
    if [ -n "$TIMEOUT_BIN" ]; then
        "$TIMEOUT_BIN" "$wt_secs" "$@" && return 0 || return $?
    fi
    "$@" &
    wt_pid=$!
    ( sleep "$wt_secs"; kill "$wt_pid" 2>/dev/null ) >/dev/null 2>&1 &
    wt_watch=$!
    wt_rc=0
    wait "$wt_pid" || wt_rc=$?
    kill "$wt_watch" 2>/dev/null || true
    return "$wt_rc"
}

# The command that installs a component on THIS system (package names differ per manager), printed in a hint. (What
# the script may install itself after asking is in sshd_fix.) Like tailscale's install.sh the manager comes from what is on the PATH, not from
# the distro name, so an unknown distro still gets a usable hint.
pkg_hint() {
    p=$1
    case "$PKG" in
        opkg) case "$1" in curl) p=curl ;; openssh) p="openssh-client openssh-keygen" ;; dropbear) p=dropbear ;; dropbearconvert) p=dropbearconvert ;; ca) p=ca-bundle ;; sshd) p="dropbear && /etc/init.d/dropbear start" ;; esac; printf 'opkg install %s' "$p" ;;
        apk) case "$1" in curl) p=curl ;; openssh) p="openssh-client openssh-keygen" ;; dropbear) p=dropbear ;; dropbearconvert) if [ -f /etc/openwrt_release ]; then p=dropbearconvert; else p=dropbear-convert; fi ;; ca) p=ca-certificates ;; sshd) p="openssh-server && rc-service sshd start" ;; esac; printf 'apk add %s' "$p" ;;
        apt) case "$1" in curl) p=curl ;; openssh) p=openssh-client ;; dropbear|dropbearconvert) p=dropbear-bin ;; ca) p=ca-certificates ;; sshd) p=openssh-server ;; esac; printf 'sudo apt install %s' "$p" ;;
        dnf|yum) case "$1" in curl) p=curl ;; openssh) p=openssh-clients ;; dropbear) p=dropbear ;; ca) p=ca-certificates ;; sshd) p="openssh-server && sudo systemctl enable --now sshd" ;; esac; printf 'sudo %s install %s' "$PKG" "$p" ;;
        zypper) case "$1" in curl) p=curl ;; openssh) p=openssh-clients ;; dropbear) p=dropbear ;; ca) p=ca-certificates ;; sshd) p=openssh-server ;; esac; printf 'sudo zypper install %s' "$p" ;;
        pacman) case "$1" in curl) p=curl ;; openssh) p=openssh ;; dropbear) p=dropbear ;; ca) p=ca-certificates ;; sshd) p="openssh && sudo systemctl enable --now sshd" ;; esac; printf 'sudo pacman -S %s' "$p" ;;
        brew) case "$1" in curl) p=curl ;; openssh) p=openssh ;; dropbear) p=dropbear ;; ca) p=ca-certificates ;; sshd) p="(turn on Remote Login in System Settings)" ;; esac; printf 'brew install %s' "$p" ;;
        pkg) case "$1" in curl) p=curl ;; openssh) p=openssh-portable ;; dropbear) p=dropbear ;; ca) p=ca_root_nss ;; sshd) p="(enable sshd in /etc/rc.conf)" ;; esac; printf 'pkg install %s' "$p" ;;
        *) printf 'install %s with this system'"'"'s package manager' "$1" ;;
    esac
}

# --- something missing that Telepy can install: say, ask, and only then do it ----------------------------------------
# Asked on the terminal (/dev/tty: `curl | sh` reads the script from stdin). 0 = yes. Enter is yes ([Y/n]); end of input
# is no. --yes answers yes without asking. No terminal to ask (automation, `ssh host 'curl … | sh'` without -t, a
# container without -t) = no, with ASK_NO_TTY=1: nothing is ever installed on an unanswered question.
ask_yes() {
    ASK_NO_TTY=0
    [ "$YES" -eq 0 ] || return 0
    if ! (exec </dev/tty >/dev/tty) 2>/dev/null; then ASK_NO_TTY=1; return 1; fi
    printf '%s [Y/n] ' "$1" >/dev/tty
    ay_answer=n
    IFS= read -r ay_answer </dev/tty || ay_answer=n
    case "$ay_answer" in ""|[Yy]|[Yy][Ee][Ss]) return 0 ;; esac
    return 1
}

# offer_fix WHAT WHY COMMANDS [NOTE]: something this machine lacks. Says what is missing, why Telepy needs it and the
# exact commands, then runs them only when the answer is yes (or --yes). No, or no terminal to ask: stops here with the
# commands to run by hand. --check only reports. Returns 0 once the commands ran without an error.
offer_fix() {
    say ""
    say "Missing: $1"
    say "  Why: $2"
    say "  The commands: $3"
    [ -z "${4:-}" ] || say "  $4"
    if [ "$CHECK_ONLY" -eq 1 ]; then
        note "(--check installs nothing; the join command offers this and asks first)"
        return 1
    fi
    if ask_yes "Run them now?"; then
        step "Running: $3"
        # stdin = nothing: with `curl | sh` it is the rest of this script, which a package manager must not read.
        if sh -c "$3" </dev/null; then return 0; fi
        die "that did not work (see above). Fix it or run the commands yourself, then run the join command again."
    fi
    if [ "$ASK_NO_TTY" -eq 1 ]; then
        die "nothing was installed: there is no terminal here to ask on. Run the commands above yourself and then the join command again, or add --yes to the join command to let it install them."
    fi
    die "nothing was installed (you answered no). To do it yourself, run the commands above, then the join command again."
}

# Nothing answers on the SSH port (and the port was not chosen with --ssh-port): Telepy reaches this machine through
# its SSH server, so offer to start the one that is installed, else to install one — only through a package manager
# this script knows; Dropbear when Dropbear is what is here (never OpenSSH next to it). Sets SSHD_FIX (empty = nothing
# Telepy can do here: the caller stops with the hint, as before) and SSHD_WHAT.
sshd_fix() {
    SSHD_FIX=""; SSHD_WHAT=""; SSHD_NOTE=""
    # A server that runs (on another port, or started by systemd's ssh.socket on demand) is not "missing": nothing to fix
    # here, the caller stops with the hint to pass --ssh-port.
    if pidof sshd >/dev/null 2>&1 || pidof dropbear >/dev/null 2>&1; then return 0; fi
    if have systemctl && [ -d /run/systemd/system ] && systemctl is-active --quiet ssh.socket 2>/dev/null; then return 0; fi
    sf_sudo=""
    if [ "$IS_ROOT" -eq 0 ]; then
        have sudo || return 0
        sf_sudo="sudo "
    fi
    # The server that is here. Both programs present (Debian's dropbear-bin next to a stopped OpenSSH): the one that has
    # a service to start wins, OpenSSH when Dropbear has none.
    sf_kind=""; sf_db=0; sf_os=0
    if have dropbear || [ -x /usr/sbin/dropbear ]; then sf_db=1; fi
    if have sshd || [ -x /usr/sbin/sshd ]; then sf_os=1; fi
    if [ "$sf_db" -eq 1 ] && { [ "$sf_os" -eq 0 ] || [ -x /etc/init.d/dropbear ] || systemctl cat dropbear.service >/dev/null 2>&1; }; then sf_kind=dropbear
    elif [ "$sf_os" -eq 1 ]; then sf_kind=openssh
    fi
    sf_install=""
    # OpenWrt (procd) uses Dropbear, whichever package manager it has (opkg, or apk since 25.x).
    sf_openwrt=0
    if [ -f /etc/rc.common ] && [ -x /sbin/procd ]; then sf_openwrt=1; fi
    if [ -z "$sf_kind" ] && [ "$sf_openwrt" -eq 1 ]; then
        case "$PKG" in
            opkg) sf_kind=dropbear; sf_install="${sf_sudo}opkg update && ${sf_sudo}opkg install dropbear" ;;
            apk) sf_kind=dropbear; sf_install="${sf_sudo}apk update && ${sf_sudo}apk add dropbear" ;;
            *) return 0 ;;
        esac
    fi
    if [ -z "$sf_kind" ]; then
        case "$PKG" in
            apt) sf_kind=openssh; sf_install="${sf_sudo}apt-get update && ${sf_sudo}env DEBIAN_FRONTEND=noninteractive apt-get install -y openssh-server" ;;
            dnf|yum) sf_kind=openssh; sf_install="${sf_sudo}$PKG install -y openssh-server" ;;
            zypper) sf_kind=openssh; sf_install="${sf_sudo}zypper --non-interactive install openssh-server" ;;
            pacman) sf_kind=openssh; sf_install="${sf_sudo}pacman -S --noconfirm --needed openssh" ;;
            apk) sf_kind=openssh; sf_install="${sf_sudo}apk add openssh-server" ;;
            opkg) sf_kind=dropbear; sf_install="${sf_sudo}opkg update && ${sf_sudo}opkg install dropbear" ;;
            *) return 0 ;;
        esac
    fi
    # Dropbear's programs without its service (Debian's dropbear-bin, e.g. for dropbear-initramfs): the service comes
    # with the dropbear package.
    if [ "$sf_kind" = dropbear ] && [ -z "$sf_install" ] && have systemctl && [ -d /run/systemd/system ] \
        && ! systemctl cat dropbear.service >/dev/null 2>&1; then
        [ "$PKG" = apt ] || return 0
        sf_install="${sf_sudo}apt-get update && ${sf_sudo}env DEBIAN_FRONTEND=noninteractive apt-get install -y dropbear"
    fi
    # How to start it, now and at every boot, with what runs this machine.
    sf_start=""
    if [ "$sf_kind" = dropbear ]; then
        if have systemctl && [ -d /run/systemd/system ]; then sf_start="${sf_sudo}systemctl enable --now dropbear"
        elif have rc-service; then sf_start="${sf_sudo}rc-update add dropbear default && ${sf_sudo}rc-service dropbear start"
        elif [ -f /etc/rc.common ] || [ -n "$sf_install" ] || [ -x /etc/init.d/dropbear ]; then sf_start="${sf_sudo}/etc/init.d/dropbear enable && ${sf_sudo}/etc/init.d/dropbear start"
        fi
    else
        if have systemctl && [ -d /run/systemd/system ]; then
            # Debian / Ubuntu call the unit ssh, the others sshd. Not installed yet: the package's unit is not known
            # either, so the command picks whichever exists once it is.
            sf_start="${sf_sudo}systemctl enable --now \$(systemctl cat ssh.service >/dev/null 2>&1 && echo ssh || echo sshd)"
        elif have rc-service; then sf_start="${sf_sudo}rc-update add sshd default && ${sf_sudo}rc-service sshd start"
        elif have service; then sf_start="${sf_sudo}service \$([ -x /etc/init.d/ssh ] && echo ssh || echo sshd) start"
        else
            # No service manager (a container): start the daemon itself; it needs host keys and its privilege-separation folder.
            sf_start="${sf_sudo}ssh-keygen -A && ${sf_sudo}mkdir -p /run/sshd && ${sf_sudo}\$(command -v sshd || echo /usr/sbin/sshd)"
            SSHD_NOTE="No service manager was found (a container?): sshd is started now but not again at boot."
        fi
    fi
    [ -n "$sf_start" ] || return 0
    if [ -n "$sf_install" ]; then
        if [ "$sf_kind" = dropbear ]; then SSHD_WHAT="an SSH server (nothing answers on port $SSH_PORT and none is installed): Dropbear, from $PKG"
        else SSHD_WHAT="an SSH server (nothing answers on port $SSH_PORT and none is installed): OpenSSH's server, from $PKG"; fi
        SSHD_FIX="$sf_install && $sf_start"
    else
        if [ "$sf_kind" = dropbear ]; then SSHD_WHAT="a running SSH server: Dropbear is installed, but nothing answers on port $SSH_PORT"
        else SSHD_WHAT="a running SSH server: OpenSSH's sshd is installed, but nothing answers on port $SSH_PORT"; fi
        SSHD_FIX=$sf_start
    fi
    return 0
}

# What answers on $SSH_PORT: who listens and on which address (/proc/net/tcp), the banner (nc, else ssh -v), and
# so which kind of server it is. Sets LISTEN_ADDRS, SSH_HOST (unless --ssh-host), BANNER, PROBE_REFUSED, SERVER_KIND,
# SERVER_DESC. Run again after an SSH server was installed or started (offer_sshd).
detect_ssh_server() {
    SERVER_KIND=unknown
    SERVER_DESC=""
    # Who listens on that port, and on which address? (Dropbear bound to the LAN interface only does not answer on
    # 127.0.0.1; the host-key check and the tunnel's target must then use that LAN address.)
    LISTEN_ADDRS=""
    if [ -r /proc/net/tcp ]; then
        hexport=$(printf '%04X' "$SSH_PORT")
        LISTEN_ADDRS=$(cat /proc/net/tcp /proc/net/tcp6 2>/dev/null | awk -v p="$hexport" '$4 == "0A" { split($2, a, ":"); if (a[2] == p) print a[1] }' | sort -u)
    fi
    SSH_HOST=$SSH_HOST_OPT
    if [ -z "$SSH_HOST" ]; then
        SSH_HOST=127.0.0.1
        if [ -n "$LISTEN_ADDRS" ]; then
            if printf '%s\n' "$LISTEN_ADDRS" | grep -qE '^(00000000|0100007F|00000000000000000000000000000000|0000000000000000FFFF00000100007F)$'; then
                SSH_HOST=127.0.0.1
            else
                # Little-endian hex IPv4 (e.g. 0101A8C0 = 192.168.1.1): use the first bound address.
                first=$(printf '%s\n' "$LISTEN_ADDRS" | grep -E '^[0-9A-F]{8}$' | head -n 1)
                if [ -n "$first" ]; then
                    SSH_HOST=$(printf '%d.%d.%d.%d' "0x$(printf '%s' "$first" | cut -c7-8)" "0x$(printf '%s' "$first" | cut -c5-6)" "0x$(printf '%s' "$first" | cut -c3-4)" "0x$(printf '%s' "$first" | cut -c1-2)")
                    note "the SSH server listens only on $SSH_HOST (not on 127.0.0.1): the tunnel will target that address"
                fi
            fi
        fi
    elif [ -n "$LISTEN_ADDRS" ]; then
        note "listening sockets on port $SSH_PORT: $(printf '%s' "$LISTEN_ADDRS" | tr '\n' ' ')"
    fi
    [ -r /proc/net/tcp ] && [ -z "$LISTEN_ADDRS" ] && warn "nothing seems to listen on TCP port $SSH_PORT (checked /proc/net/tcp)"
    # The server's banner says what it is (ssh-keyscan is not needed for that). A server that refuses for a moment is
    # waited for: the line read last is its banner then.
    BANNER=""
    PROBE_REFUSED=0
    PROBE_NOLISTEN=0
    sshd_ask
    sshd_wait_if_refused || true
    case "$SSHD_LINE" in SSH-*) BANNER=$SSHD_LINE ;; esac
    # Refused is proof that nothing listens; a timeout or an unreachable address is not.
    case "$SSHD_NONE" in refused) PROBE_REFUSED=1; PROBE_NOLISTEN=1 ;; away) PROBE_REFUSED=1 ;; esac
    case "$BANNER" in
        SSH-*dropbear*)
            # OpenWrt's Dropbear hides its version in the banner ("SSH-2.0-dropbear"); the local binary knows it.
            SERVER_KIND=dropbear
            dbver=$(printf '%s' "$BANNER" | sed 's/.*dropbear_\{0,1\}//; s/[^0-9.].*//')
            [ -n "$dbver" ] || { have dropbear && dbver=$(dropbear -V 2>&1 | sed -n 's/.*v\([0-9.]*\).*/\1/p' | head -n 1); } || true
            SERVER_DESC="Dropbear${dbver:+ $dbver}" ;;
        SSH-*OpenSSH*) SERVER_KIND=openssh; SERVER_DESC=$(printf '%s' "$BANNER" | sed 's/^SSH-[0-9.]* //; s/ .*//') ;;
        SSH-*) SERVER_KIND=other; SERVER_DESC=$(printf '%s' "$BANNER" | sed 's/^SSH-[0-9.]* //') ;;
        "")
            # No banner and nothing refused the connection: decide by what is installed (the handshake below still has to succeed).
            if [ "$PROBE_REFUSED" -eq 1 ]; then :
            elif pidof dropbear >/dev/null 2>&1; then SERVER_KIND=dropbear; SERVER_DESC="Dropbear $(dropbear -V 2>&1 | sed -n 's/.*v\([0-9.]*\).*/\1/p' | head -n 1)"
            elif pidof sshd >/dev/null 2>&1 || [ -d /etc/ssh ]; then SERVER_KIND=openssh; SERVER_DESC="OpenSSH (banner not read)"
            fi ;;
    esac
}

# JSON string value: only safe characters survive (nothing here needs quotes or backslashes).
jstr() { printf '%s' "$1" | tr -cd 'A-Za-z0-9 ._()/:+=@,-' | cut -c1-120; }

# The filesystem type under a path (/proc/mounts, longest mount point wins). Empty when unknown.
fs_type() {
    [ -r /proc/mounts ] || return 0
    ft_best=""; ft_type=""
    while read -r ft_dev ft_mnt ft_fs ft_rest; do
        case "$1" in
            "$ft_mnt"|"$ft_mnt"/*|"${ft_mnt%/}"/*)
                if [ "${#ft_mnt}" -ge "${#ft_best}" ]; then ft_best=$ft_mnt; ft_type=$ft_fs; fi ;;
        esac
    done < /proc/mounts
    printf '%s' "$ft_type"
}

# --- integrity of this very file (only when run from a file; `curl | sh` cannot re-read itself) ------------
# Telepy appends "# telepy-sha256: <hex>" over everything before it. A paste that lost characters, a CRLF
# conversion or a BOM is reported as a damaged file instead of a baffling ash syntax error.
self_check() {
    sc_file=$1
    [ -n "$sc_file" ] && [ -f "$sc_file" ] || { SELF_CHECK="not checked (piped)"; return 0; }
    if [ "$(head -c 3 "$sc_file" | tr -d '\357\273\277' | wc -c | tr -d ' ')" = 0 ]; then
        die "$sc_file starts with a UTF-8 byte-order mark; download it again (curl -o / wget -O), do not save it from an editor"
    fi
    if grep -q "$(printf '\r')" "$sc_file" 2>/dev/null; then
        die "$sc_file has Windows line endings (CRLF); download it again instead of copying it through an editor"
    fi
    sc_want=$(tail -n 1 "$sc_file" | sed -n 's/^# telepy-sha256: \([0-9a-f]*\)$/\1/p')
    if [ -z "$sc_want" ]; then
        SELF_CHECK="no checksum line (incomplete download or an older server)"
        warn "this file has no checksum line at the end: the download may be incomplete"
        return 0
    fi
    if have sha256sum; then sc_got=$(sed '$d' "$sc_file" | sha256sum | cut -d' ' -f1)
    elif have shasum; then sc_got=$(sed '$d' "$sc_file" | shasum -a 256 | cut -d' ' -f1)
    elif have openssl; then sc_got=$(sed '$d' "$sc_file" | openssl dgst -sha256 | sed 's/^.*= *//')
    else SELF_CHECK="no sha256 tool to verify with"; return 0; fi
    [ "$sc_got" = "$sc_want" ] || die "$sc_file is damaged or incomplete (checksum mismatch); download it again"
    SELF_CHECK="ok"
}

# --- HTTP (curl, GNU/BusyBox wget, or OpenWrt's uclient-fetch) ---------------------------------------------
# Device endpoints are asked with ?soft=1: Telepy then always answers 200 and puts the real status in a first
# line STATUS=…, because wget / uclient-fetch neither show the status code nor keep an error body.
# Sets HTTP_STATUS and HTTP_BODY; returns 1 when nothing came back (network, TLS, timeout).
HTTP_TIMEOUT=25
http() {
    h_url=$2
    case "$h_url" in *\?*) h_url="$h_url&soft=1" ;; *) h_url="$h_url?soft=1" ;; esac
    HTTP_ERR=""
    case "$HTTP_TOOL" in
        curl)
            if [ "$#" -ge 3 ]; then
                # The body (it carries the token) goes through stdin, never on curl's command line, where any account
                # on this machine could read it in the process list. printf is the shell's own, not a process.
                HTTP_OUT=$(printf '%s' "$3" | curl -sS --connect-timeout 10 --max-time "$HTTP_TIMEOUT" -X "$1" -H 'Content-Type: application/json' --data-binary @- "$h_url" 2>"$TMP/http.err") || { HTTP_ERR=$(cat "$TMP/http.err"); return 1; }
            else
                HTTP_OUT=$(curl -sS --connect-timeout 10 --max-time "$HTTP_TIMEOUT" "$h_url" 2>"$TMP/http.err") || { HTTP_ERR=$(cat "$TMP/http.err"); return 1; }
            fi ;;
        *)
            if [ "$#" -ge 3 ] && [ "$HTTP_POST_FILE" -eq 1 ]; then
                # The body from a file in this run's private folder (0700), not on the command line.
                ( umask 077; printf '%s' "$3" > "$TMP/http.body" ) || { HTTP_ERR="cannot write $TMP/http.body"; return 1; }
                h_rc=0
                HTTP_OUT=$("$HTTP_TOOL" -q -T "$HTTP_TIMEOUT" -O - --post-file="$TMP/http.body" "$h_url" 2>"$TMP/http.err") || h_rc=$?
                rm -f "$TMP/http.body"
                [ "$h_rc" -eq 0 ] || { HTTP_ERR=$(cat "$TMP/http.err"); return 1; }
            elif [ "$#" -ge 3 ]; then
                # A wget without --post-file: the body has to go on its command line.
                HTTP_OUT=$("$HTTP_TOOL" -q -T "$HTTP_TIMEOUT" -O - --post-data="$3" "$h_url" 2>"$TMP/http.err") || { HTTP_ERR=$(cat "$TMP/http.err"); return 1; }
            else
                HTTP_OUT=$("$HTTP_TOOL" -q -T "$HTTP_TIMEOUT" -O - "$h_url" 2>"$TMP/http.err") || { HTTP_ERR=$(cat "$TMP/http.err"); return 1; }
            fi ;;
    esac
    HTTP_STATUS=$(printf '%s\n' "$HTTP_OUT" | sed -n '1s/^STATUS=\([0-9]*\)$/\1/p')
    [ -n "$HTTP_STATUS" ] || { HTTP_ERR="the answer did not come from Telepy (no STATUS line): $(printf '%s' "$HTTP_OUT" | head -c 120)"; return 1; }
    HTTP_BODY=$(printf '%s\n' "$HTTP_OUT" | sed '1d')
    return 0
}
# A plain download (no STATUS line): the WebSocket carrier.
http_raw() {
    case "$HTTP_TOOL" in
        curl) curl -fsS --connect-timeout 10 --max-time 60 "$1" 2>/dev/null ;;
        *) "$HTTP_TOOL" -q -T 60 -O - "$1" 2>/dev/null ;;
    esac
}
http_hint() {
    case "$TELEPY_URL" in
        https://*) [ "$HTTP_TOOL" = curl ] || note "https with $HTTP_TOOL needs CA certificates ($(pkg_hint ca); a wrong clock also fails TLS)" ;;
    esac
    [ -z "$HTTP_ERR" ] || note "$(printf '%s' "$HTTP_ERR" | tail -n 1 | cut -c1-200)"
}
value() { printf '%s\n' "$HTTP_BODY" | sed -n "s/^$1=//p" | head -n 1; }
# The proxy of this run's environment for a message: without the password it may carry.
proxy_shown() { printf '%s' "${HTTPS_PROXY:-${https_proxy:-}}" | sed -E 's#^([A-Za-z][A-Za-z0-9+.-]*://)?[^/]*@#\1***@#'; }

# --- the web-port carrier -------------------------------------------------------------------------------------
# Telepy builds a static telepy-carrier for these platforms (the same table as the server's; MIPS routers and other
# CPUs fall back to python3 with telepy-ws.py). Sets CARRIER_TARGET (empty = no prebuilt binary for this machine).
carrier_target() {
    case "$OS/$ARCH" in
        Linux/x86_64|Linux/amd64) CARRIER_TARGET=x86_64-unknown-linux-musl ;;
        Linux/aarch64|Linux/arm64) CARRIER_TARGET=aarch64-unknown-linux-musl ;;
        Linux/armv7l|Linux/armv7|Linux/armv8l) CARRIER_TARGET=armv7-unknown-linux-musleabihf ;;
        Linux/armv6l|Linux/armv6) CARRIER_TARGET=arm-unknown-linux-musleabihf ;;
        Darwin/arm64|Darwin/aarch64) CARRIER_TARGET=aarch64-apple-darwin ;;
        Darwin/x86_64) CARRIER_TARGET=x86_64-apple-darwin ;;
        *) CARRIER_TARGET="" ;;
    esac
}
# Get a carrier into $TMP: the prebuilt binary (sha256 from Telepy, then --version must run), else python3. Sets
# CARRIER (binary | python3), WS_CMD (what the wrapper execs), CARRIER_DESC (for messages) and CARRIER_FACT (reported
# to Telepy); on failure CARRIER stays empty and CARRIER_WHY says why.
fetch_carrier() {
    CARRIER_WHY=""
    if [ "$CARRIER_OPT" != python ] && [ -n "$CARRIER_TARGET" ]; then
        if http GET "$TELEPY_URL/api/join/carrier/$CARRIER_TARGET/sha256" && [ "$HTTP_STATUS" = 200 ]; then
            fc_want=$(value SHA256); fc_ver=$(value VERSION)
            WS_BIN="$TMP/telepy-ws.bin"
            if http_raw "$TELEPY_URL/api/join/carrier/$CARRIER_TARGET" > "$WS_BIN" && [ -s "$WS_BIN" ]; then
                fc_got=""
                if have sha256sum; then fc_got=$(sha256sum "$WS_BIN" | cut -d' ' -f1)
                elif have shasum; then fc_got=$(shasum -a 256 "$WS_BIN" | cut -d' ' -f1)
                elif have openssl; then fc_got=$(openssl dgst -sha256 "$WS_BIN" | sed 's/^.*= *//'); fi
                if [ -n "$fc_got" ] && [ "$fc_got" != "$fc_want" ]; then
                    CARRIER_WHY="the downloaded telepy-carrier does not match the checksum Telepy published"
                elif chmod 700 "$WS_BIN" && carrier_exec "$WS_BIN" --version >/dev/null 2>&1; then
                    CARRIER=binary; WS_CMD=$WS_BIN
                    CARRIER_DESC="telepy-carrier${fc_ver:+ $fc_ver} ($CARRIER_TARGET${fc_got:+, checksum verified})"
                    CARRIER_FACT="binary $CARRIER_TARGET"
                    return 0
                else
                    CARRIER_WHY="the downloaded telepy-carrier cannot run here (the wrong CPU, or a noexec temporary directory)"
                fi
            else
                CARRIER_WHY="cannot download telepy-carrier for $CARRIER_TARGET from Telepy"
            fi
        else
            fc_err=$(value ERROR 2>/dev/null)
            CARRIER_WHY="Telepy has no telepy-carrier for $CARRIER_TARGET${fc_err:+ ($fc_err)}"
        fi
        [ "$CARRIER_OPT" = binary ] && return 1
        note "$CARRIER_WHY; trying python3"
    fi
    if [ "$CARRIER_OPT" != binary ] && [ -n "$PYTHON" ]; then
        WS_PY="$TMP/telepy-ws.py"
        if http_raw "$TELEPY_URL/api/join/telepy-ws.py" > "$WS_PY" && [ -s "$WS_PY" ]; then
            chmod 700 "$WS_PY"
            CARRIER=python3; WS_CMD="$PYTHON $WS_PY"; CARRIER_DESC="python3 ($PYTHON) with telepy-ws.py"; CARRIER_FACT=python3
            return 0
        fi
        CARRIER_WHY="cannot download the python3 carrier from Telepy"
    fi
    [ -n "$CARRIER_WHY" ] || CARRIER_WHY="no prebuilt telepy-carrier for $OS/$ARCH and no python3 on this machine (installing python3 would do)"
    return 1
}
# The built-in client: the same prebuilt telepy-carrier (fetched and checked as above) runs the tunnel itself with
# `telepy-carrier tunnel`. Sets CLIENT=builtin, SSH_BIN and CLIENT_DESC; on failure CARRIER_WHY says why. A carrier too
# old to know `tunnel` stays usable as a web-port carrier.
builtin_client() {
    [ "$CARRIER_OPT" != python ] || { CARRIER_WHY="--carrier python leaves no telepy-carrier to run the tunnel"; return 1; }
    [ -n "$CARRIER_TARGET" ] || { CARRIER_WHY="Telepy builds no telepy-carrier for $OS/$ARCH"; return 1; }
    if [ "$CARRIER" != binary ]; then
        bc_opt=$CARRIER_OPT; CARRIER_OPT=binary
        fetch_carrier && bc_rc=0 || bc_rc=$?
        CARRIER_OPT=$bc_opt
        [ "$bc_rc" -eq 0 ] || return 1
    fi
    if ! carrier_exec "$WS_BIN" tunnel --help 2>/dev/null | grep -q 'telepy-carrier tunnel'; then
        CARRIER_WHY="the telepy-carrier this Telepy serves is older and has no built-in client (update Telepy)"
        return 1
    fi
    CLIENT=builtin; SSH_BIN=$WS_BIN
    CLIENT_DESC="builtin ($CARRIER_DESC)"
    return 0
}
# The built-in client's way to Telepy: the SSH port, the web port, or both (the SSH port first, like the carrier), in
# BI_NET / BI_PROXY. A proxy only matters for the web port; without one the variables of a service-less environment are
# ignored. Set once the gateway is known, and again when the built-in client takes over from OpenSSH (keepalive_client).
builtin_net() {
    BI_NET="--server $GATEWAY_HOST:$GATEWAY_PORT"
    BI_PROXY="--no-proxy"
    [ "$CLIENT" = builtin ] && [ "$VIA_WEB" -ne 0 ] || return 0
    [ "$VIA_WEB" -eq 1 ] && BI_NET="--ws $WS_URL"
    [ "$VIA_WEB" -eq 2 ] && BI_NET="--server $GATEWAY_HOST:$GATEWAY_PORT --ws $WS_URL"
    [ -z "${HTTPS_PROXY:-${https_proxy:-}}" ] || BI_PROXY="--proxy ${HTTPS_PROXY:-$https_proxy}"
    # The site's User-Agent rides with the proxy choice (the probe and the service get both), only when this binary
    # knows the option: an unknown one would stop the tunnel.
    if [ -n "$CARRIER_UA" ]; then
        if carrier_exec "$SSH_BIN" tunnel --help 2>&1 | grep -q -- '--user-agent'; then
            BI_PROXY="$BI_PROXY --user-agent $CARRIER_UA"
        else
            note "this built-in client predates the site's User-Agent setting: it sends its own"
            # Not written to the settings either: the launcher would hand the binary an option it does not know.
            CARRIER_UA=""
        fi
    fi
}
# The built-in client's view of an SSH server: `tunnel --probe` does a full key exchange without offering a key. Prints
# the probe's lines (PROBE= / HOST_KEY= / FINGERPRINT= / WAY=, its messages start with "telepy-carrier:"); returns its
# exit code (0 = handshake done, 3 = another host key, 4 = nothing reachable).
builtin_probe() {
    if [ "$DJ_ON" -eq 1 ]; then dj_run 40 "$SSH_BIN" tunnel --probe "$@" 2>&1
    else with_timeout 40 "$SSH_BIN" tunnel --probe "$@" 2>&1 </dev/null; fi
}
values() { printf '%s\n' "$HTTP_BODY" | sed -n "s/^$1=//p"; }

# --- when this machine's SSH server refuses connections for a while --------------------------------------------
# OpenSSH (9.8 and later, PerSourcePenalties) adds up the connections of one address that end without a login; from 15 s
# on it answers that address with one line instead of its banner until the time is over. One run stays far below that;
# several in a row, or something else on this machine that keeps connecting, may not. It is the server's own rule and is
# left alone: the run waits. Only that very line counts, never a server that is silent, closed or another one.
sshd_refuses() {
    case "$(printf '%s' "$1" | tr -d '\r')" in "Not allowed at this time") return 0 ;; esac
    return 1
}
# The one place that asks this machine's SSH server what it says first: one connection that offers nothing. Sets
# SSHD_LINE (its banner, or the one line of a refusal; "" = neither was read) and SSHD_NONE (why not, when the OpenSSH
# client was the one to ask: refused = nothing listens there, away = no route or no answer in time; "" = not known).
# Never in a subshell: the caller reads both.
sshd_said() { case "$SSHD_LINE" in SSH-*) return 0 ;; esac; sshd_refuses "$SSHD_LINE"; }
sshd_ask() {
    SSHD_LINE=""; SSHD_NONE=""
    if have nc; then
        # -w: give up after 3 s (macOS and most BusyBox builds); the GL.iNet BusyBox nc has no -w and prints its usage
        # instead, so a second try runs nc under the watchdog. The server sends its banner first.
        SSHD_LINE=$(printf '' | nc -w 3 "$SSH_HOST" "$SSH_PORT" 2>/dev/null | head -n 1 | tr -d '\r' || true)
        sshd_said || SSHD_LINE=$(with_timeout 3 nc "$SSH_HOST" "$SSH_PORT" 2>/dev/null </dev/null | head -n 1 | tr -d '\r' || true)
    fi
    # No nc, one that cannot reach this address (an IPv4-only one and ::1), or a server that says something else before
    # its banner: the client reads past that, and says why when there is no answer.
    if ! sshd_said && [ -n "$OSSH_BIN" ]; then
        sa_out=$(with_timeout 10 "$OSSH_BIN" -F /dev/null -v -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o PubkeyAuthentication=no \
            -o PasswordAuthentication=no -o KbdInteractiveAuthentication=no -p "$SSH_PORT" "$TARGET_USER@$SSH_HOST" true 2>&1 </dev/null || true)
        SSHD_LINE=$(printf '%s\n' "$sa_out" | sed -n 's/.*remote software version /SSH-2.0-/p' | head -n 1 | tr -d '\r')
        [ -n "$SSHD_LINE" ] || SSHD_LINE=$(printf '%s\n' "$sa_out" | sed -n 's/.*banner line 0: //p' | head -n 1 | tr -d '\r')
        case "$sa_out" in *"Connection refused"*) SSHD_NONE=refused ;; *"timed out"*|*"No route"*|*"Network is unreachable"*) SSHD_NONE=away ;; esac
    fi
}
# After sshd_ask, when it refused: wait until it answers again. 0 = it did refuse and answers now (SSHD_LINE is its
# banner): do the failed step once more. 1 = that is not the reason. The time waited is counted for the whole run.
SSHD_WAITED=0
sshd_wait_if_refused() {
    sshd_refuses "$SSHD_LINE" || return 1
    say "this machine's SSH server refuses new connections for a moment (OpenSSH does that after many in a row); waiting for it"
    while [ "$SSHD_WAITED" -lt 90 ]; do
        sleep 5
        SSHD_WAITED=$((SSHD_WAITED + 5))
        sshd_ask
        # Only its banner says so: silence may be a server that was stopped meanwhile.
        case "$SSHD_LINE" in SSH-*) note "it answers again ($SSHD_WAITED s)"; return 0 ;; esac
    done
    die "this machine's SSH server still refuses new connections from this machine (OpenSSH's PerSourcePenalties; it lasts up to 10 minutes). Run this again later. Nothing was registered."
}
# A step failed: was a refusal the reason? One more connection to ask, then the wait above.
sshd_wait() { sshd_ask; sshd_wait_if_refused; }

# --- host key verification -----------------------------------------------------------------------------------
# Every probe of this machine's SSH server names the account Telepy will log in to and offers no key or password. Never a
# made-up name: OpenSSH counts one as an attack (PerSourcePenalties, since 9.8; "invalid user" costs 5 s each) and
# after a few refuses this address for a while, which is also where Telepy's own login through the tunnel comes from.
# verify_host_key TYPE BASE64 → 0 when a strict handshake with exactly this key succeeds (the connection gets past
# the host-key check; authentication is not attempted, so "Permission denied" is the success marker for OpenSSH).
# 1 = mismatch (the server has another key), 2 = no server / cannot connect, 3 = could not tell, 4 = a key kind this
# client does not check.
verify_host_key() {
    vh_type=$1; vh_key=$2
    vh_kh="$TMP/verify.known_hosts"
    case "$CLIENT" in
        openssh)
            printf 'telepy-local %s %s\n' "$vh_type" "$vh_key" > "$vh_kh"
            vh_algs=$vh_type
            [ "$vh_type" = ssh-rsa ] && vh_algs="rsa-sha2-512,rsa-sha2-256,ssh-rsa"
            vh_rc=0
            vh_out=$(with_timeout 20 "$SSH_BIN" -F /dev/null -o BatchMode=yes -o StrictHostKeyChecking=yes -o "UserKnownHostsFile=$vh_kh" \
                -o HostKeyAlias=telepy-local -o "HostKeyAlgorithms=$vh_algs" -o PubkeyAuthentication=no -o PasswordAuthentication=no \
                -o KbdInteractiveAuthentication=no -o IdentitiesOnly=yes -o LogLevel=ERROR -p "$SSH_PORT" "$TARGET_USER@$SSH_HOST" true 2>&1 </dev/null) || vh_rc=$?
            # Logged in: a server that lets this account in without a key or password.
            [ "$vh_rc" -ne 0 ] || return 0
            case "$vh_out" in
                *"Host key verification failed"*|*"REMOTE HOST IDENTIFICATION"*|*"host key for"*"differs"*) return 1 ;;
                *"Permission denied"*|*"no more authentication"*) return 0 ;;
                *"Connection refused"*|*"timed out"*|*"Timeout"*|*"Could not resolve"*|*"No route"*|*"Connection reset"*|*"Connection closed"*) return 2 ;;
                *"no matching host key type"*) return 3 ;;
                *) return 3 ;;
            esac ;;
        dbclient)
            # No usable key and no tty: a completed handshake ends in "exited: Interrupted." (password prompt without a
            # tty) or "exited: No auth methods could be used."; -i /dev/null would crash dbclient 2022.82 ("Bad buf_getptr").
            mkdir -p "$TMP/probe-home/.ssh"
            printf '%s %s %s\n' "$SSH_HOST" "$vh_type" "$vh_key" > "$TMP/probe-home/.ssh/known_hosts"
            vh_rc=0
            vh_out=$(HOME="$TMP/probe-home" with_timeout 20 "$SSH_BIN" -i "$TMP/no-such-key" -p "$SSH_PORT" "$TARGET_USER@$SSH_HOST" true 2>&1 </dev/null) || vh_rc=$?
            [ "$vh_rc" -ne 0 ] || return 0
            case "$vh_out" in
                *"host key mismatch"*|*"Didn't validate host key"*|*"not in the trusted hosts"*) return 1 ;;
                *"Connect failed"*|*"Connection refused"*|*"timed out"*|*"Remote closed the connection"*) return 2 ;;
                # Only an exchange that got as far as authentication: "No matching algo …" also ends in "exited: ".
                *"exited: No auth methods could be used"*|*"exited: Interrupted"*) return 0 ;;
                *) return 3 ;;
            esac ;;
        builtin)
            # It checks ed25519 / ecdsa host keys (no RSA code in it, to stay small): an RSA candidate is skipped (4).
            case "$vh_type" in ssh-rsa|ssh-dss|rsa-*) return 4 ;; esac
            # Only that key is trusted (and only its kind is negotiated); no key is offered.
            builtin_probe --no-proxy --user "$TARGET_USER" --server "$SSH_HOST:$SSH_PORT" --host-key "$vh_type $vh_key" >/dev/null && vh_rc=0 || vh_rc=$?
            case "$vh_rc" in
                0) return 0 ;;
                3) return 1 ;;
                4) return 2 ;;
                *) return 3 ;;
            esac ;;
    esac
    return 3
}

# Add "TYPE BASE64" from SOURCE to the candidate list once.
add_candidate() {
    case "$1" in ssh-*|ecdsa-*|sk-*) ;; *) return 0 ;; esac
    case "$2" in ""|*[!A-Za-z0-9+/=]*) return 0 ;; esac
    case "$CANDIDATES" in *"|$1 $2|"*) return 0 ;; esac
    CANDIDATES="$CANDIDATES$3|$1 $2|
"
}

# A strict handshake with every candidate that had none yet; `RESULT|SOURCE|TYPE BASE64` lines in $TMP/verified.
check_candidates() {
    printf '%s' "$CANDIDATES" | while IFS='|' read -r src pair rest; do
        if [ -z "$pair" ] || grep -qF -- "|$pair" "$TMP/verified"; then continue; fi
        # shellcheck disable=SC2086
        set -- $pair
        verify_host_key "$1" "$2" && rc=0 || rc=$?
        printf '%s|%s|%s\n' "$rc" "$src" "$pair" >> "$TMP/verified"
    done
}

# When the key files did not say (no candidate passed, $hk_enough): the server is asked for its keys, and each is then
# checked like the others. Only then: a scan is one connection for every kind of key (see sshd_refuses).
ask_host_keys() {
    # Every kind of key is a connection of its own, so RSA is asked for only when none of the others will do; the plain
    # scan is for an ssh-keyscan that does not know a kind.
    # No -T: on some OpenWrt builds a timeout makes ssh-keyscan give up at once (the same ppoll bug as below).
    # (Loop bodies end in `if`, never in a bare `[ ] && …`: under set -e a false test as the last command of a
    # pipeline's while loop would end the whole script silently.)
    for hk_kinds in ed25519,ecdsa rsa; do
        if grep -qE "$hk_enough" "$TMP/verified" || ! have ssh-keyscan; then break; fi
        scan=$(with_timeout 15 ssh-keyscan -t "$hk_kinds" -p "$SSH_PORT" "$SSH_HOST" 2>"$TMP/scan.err" || true)
        if [ -z "$scan" ] && grep -qi 'unknown key type\|illegal option\|unknown option\|usage' "$TMP/scan.err"; then
            scan=$(with_timeout 15 ssh-keyscan -p "$SSH_PORT" "$SSH_HOST" 2>/dev/null || true)
        fi
        printf '%s\n' "$scan" | while read -r h ty k rest; do
            if [ -n "$ty" ] && [ -n "$k" ]; then printf 'ssh-keyscan|%s %s|\n' "$ty" "$k"; fi
        done > "$TMP/scan"
        while IFS='|' read -r src pair rest; do
            if [ -n "$pair" ]; then add_candidate "${pair% *}" "${pair#* }" "$src"; fi
        done < "$TMP/scan"
        check_candidates
    done
    if [ -z "$CANDIDATES" ] && [ "$CLIENT" = openssh ]; then
        # Last resort: learn the key over loopback (the same trust as ssh-keyscan: nothing but root can sit between
        # this process and 127.0.0.1), then verify it strictly like the others.
        : > "$TMP/learn.known_hosts"
        with_timeout 20 "$SSH_BIN" -F /dev/null -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o "UserKnownHostsFile=$TMP/learn.known_hosts" \
            -o HostKeyAlias=telepy-local -o PubkeyAuthentication=no -o PasswordAuthentication=no -o KbdInteractiveAuthentication=no -o LogLevel=ERROR \
            -p "$SSH_PORT" "$TARGET_USER@$SSH_HOST" true >/dev/null 2>&1 </dev/null || true
        while read -r h ty k rest; do if [ -n "$k" ]; then add_candidate "$ty" "$k" "learned over loopback"; fi; done < "$TMP/learn.known_hosts"
    fi
    if [ "$CLIENT" = builtin ] && ! have ssh-keyscan && ! grep -qE "$hk_enough" "$TMP/verified"; then
        # What ssh-keyscan would do, with the built-in client: the key the server shows over loopback (the same trust:
        # nothing but root can sit between this process and 127.0.0.1), then verified strictly like the others.
        lo_key=$(builtin_probe --no-proxy --user "$TARGET_USER" --server "$SSH_HOST:$SSH_PORT" | sed -n 's/^HOST_KEY=//p' | head -n 1 || true)
        if [ -n "$lo_key" ]; then add_candidate "${lo_key%% *}" "${lo_key#* }" "telepy-carrier tunnel --probe"; fi
    fi
    check_candidates
}

# --- gateway probe --------------------------------------------------------------------------------------------
# probe_gateway EXTRA_SSH_OPTS → GW_PROBE=ok | timeout | hostkey | unreachable | other, the client's output in GW_PROBE_OUT.
# No key is offered (PubkeyAuthentication=no): a full key exchange with the pinned host key ends in
# "Permission denied", and the gateway logs nothing for it.
probe_gateway() {
    case "$CLIENT" in
        openssh)
            # shellcheck disable=SC2086
            GW_PROBE_OUT=$(with_timeout 30 "$SSH_BIN" -F /dev/null -o BatchMode=yes -o "StrictHostKeyChecking=$STRICT" -o "UserKnownHostsFile=$KNOWN_HOSTS" \
                -o "HostKeyAlias=$ALIAS" -o PubkeyAuthentication=no -o PasswordAuthentication=no -o KbdInteractiveAuthentication=no -o IdentitiesOnly=yes \
                -o LogLevel=ERROR $1 $PROXY_OPT -p "$GATEWAY_PORT" "$GATEWAY_USER@$GATEWAY_HOST" true 2>&1 </dev/null) || true
            case "$GW_PROBE_OUT" in
                *"Permission denied"*) GW_PROBE=ok ;;
                *"Host key verification failed"*|*"REMOTE HOST IDENTIFICATION"*) GW_PROBE=hostkey ;;
                *"timed out"*|*"Timeout"*|*"timeout"*) GW_PROBE=timeout ;;
                *"Connection refused"*|*"No route"*|*"Could not resolve"*|*"Network is unreachable"*|*"Connection reset"*) GW_PROBE=unreachable ;;
                "") GW_PROBE=timeout ;;
                *) GW_PROBE=other ;;
            esac ;;
        dbclient)
            # shellcheck disable=SC2086
            GW_PROBE_OUT=$(HOME="$TMP/gw-home" with_timeout 30 "$SSH_BIN" -i "$TMP/no-such-key" $PROXY_J -p "$GATEWAY_PORT" "$GATEWAY_USER@$GATEWAY_HOST" true 2>&1 </dev/null) || true
            case "$GW_PROBE_OUT" in
                *"host key mismatch"*|*"Didn't validate host key"*|*"not in the trusted hosts"*) GW_PROBE=hostkey ;;
                *"Connect failed"*|*"Connection refused"*|*"No route"*|*"Network is unreachable"*) GW_PROBE=unreachable ;;
                *"Remote closed the connection"*) GW_PROBE=closed ;;
                *"timed out"*|*"Timeout"*) GW_PROBE=timeout ;;
                # Only an exchange that got as far as authentication: "No matching algo …" also ends in "exited: ".
                *"exited: No auth methods could be used"*|*"exited: Interrupted"*) GW_PROBE=ok ;;
                "") GW_PROBE=timeout ;;
                *) GW_PROBE=other ;;
            esac ;;
        builtin)
            # The same way the service will connect (BI_NET: the SSH port and / or the web port), no key offered.
            # shellcheck disable=SC2086
            bp_out=$(builtin_probe --user "$GATEWAY_USER" --known-hosts "$KNOWN_HOSTS" $BI_NET $BI_PROXY) || true
            GW_PROBE=$(printf '%s\n' "$bp_out" | sed -n 's/^PROBE=//p' | head -n 1)
            GW_WAY=$(printf '%s\n' "$bp_out" | sed -n 's/^WAY=//p' | head -n 1)
            GW_PROBE_OUT=$(printf '%s\n' "$bp_out" | grep '^telepy-carrier:' || true)
            [ -n "$GW_PROBE" ] || GW_PROBE=timeout ;;
    esac
}
gw_last() {
    if [ -n "$GW_PROBE_OUT" ]; then printf '%s' "$GW_PROBE_OUT" | tail -n 1 | cut -c1-120; else printf 'the connection ended without a message'; fi
}

# --- when OpenSSH's own keepalive misfires --------------------------------------------------------------------
# The keepalive probe found that this OpenSSH cannot keep a ServerAliveInterval (the handshake "times out" at once
# with it and completes without it: openwrt/openwrt #12574). Before falling back to compat mode (no SSH keepalive at
# all), a client whose keepalive is its own timer takes OpenSSH's place when one is here and passes the same gateway
# probe: the built-in client (its own 30 s timer), then dbclient (-K 30). Called only when --client named no client.
#
# The rule they all answer to: the device stays the same device. Telepy knows a device by its tunnel key, so a client
# is taken only when it runs with that very key (ID_PUB, read from the private key itself, never from a .pub next to
# it): the built-in client reads the OpenSSH-format ed25519 key; dbclient reads a Dropbear-format key, its own or one
# dropbearconvert makes from the OpenSSH one (tried here first). A device with no key yet is new either way. Two key
# files with different keys, or a key that cannot be read, leave OpenSSH in compat mode as before; so does another key
# for the gateway's name in the account's known_hosts (dbclient's, shared and matched by name).
# 0 = CLIENT, SSH_BIN, CLIENT_DESC, KEEPALIVE and KEEPALIVE_WHY are set for the new client and KEY_SWITCHED=1 (the key
# step then checks the key it ends up with against ID_PUB); 1 = OpenSSH is back, ALT_WHY says why each was passed over.
KEY_SWITCHED=0
ID_PUB=""
use_openssh() { CLIENT=openssh; SSH_BIN=$OSSH_BIN; CLIENT_DESC=$OSSH_DESC; }
# "TYPE BASE64" of a private key's own public half; empty when it cannot be read.
id_pub_openssh() { ssh-keygen -y -P '' -f "$1" </dev/null 2>/dev/null | grep -E '^(ssh-|ecdsa-|sk-)' | head -n 1 | cut -d' ' -f1,2 || true; }
id_pub_dropbear() { dropbearkey -y -f "$1" 2>/dev/null | grep -E '^(ssh-|ecdsa-)' | head -n 1 | cut -d' ' -f1,2 || true; }
# The line of a known_hosts FILE dbclient would take for HOST with key TYPE. Dropbear (cli-kex.c checkhostkey) wants
# the line to start with "HOST TYPE ", compared as text: "g.test" never matches "gxtest", and a "g.test,10.0.0.1"
# list, a leading blank or a tab is a line dbclient skips.
kh_line_for() {
    [ -r "$1" ] || return 0
    awk -v p="$2 $3 " 'index($0, p) == 1 { print; exit }' "$1" 2>/dev/null || true
}
# The built-in client in OpenSSH's place, with the ed25519 key in OpenSSH format of $1 (ID_PUB is its public half; empty =
# no key yet). 0 = it reads the key and passed the gateway probe: CLIENT, SSH_BIN, CLIENT_DESC, KEEPALIVE and
# KEY_SWITCHED are set. 1 = OpenSSH is back, with the carrier choice and the User-Agent as they were; ALT_WHY says why.
builtin_takes_over() {
    bt_saved="$CARRIER|$CARRIER_DESC|$CARRIER_FACT|$WS_BIN|$WS_PY|$WS_CMD|$CARRIER_UA"
    ALT_WHY=""
    if [ -n "$ID_PUB" ] && [ "${ID_PUB%% *}" != ssh-ed25519 ]; then
        ALT_WHY="no built-in client for a ${ID_PUB%% *} key"
    elif ! builtin_client; then
        ALT_WHY="no built-in client ($CARRIER_WHY)"
    elif [ -n "$ID_PUB" ] && [ "$("$SSH_BIN" keygen -y "$1" 2>/dev/null | cut -d' ' -f1,2)" != "$ID_PUB" ]; then
        ALT_WHY="the built-in client cannot read $1"
    else
        builtin_net
        probe_gateway
        if [ "$GW_PROBE" = ok ]; then KEEPALIVE="ssh (built-in, 30 s)"; KEY_SWITCHED=1; return 0; fi
        ALT_WHY="the built-in client did not complete a handshake ($GW_PROBE: $(gw_last))"
    fi
    use_openssh
    IFS='|' read -r CARRIER CARRIER_DESC CARRIER_FACT WS_BIN WS_PY WS_CMD CARRIER_UA <<BT_SAVED
$bt_saved
BT_SAVED
    builtin_net
    return 1
}
keepalive_client() {
    kc_first=$1
    ALT_WHY=""
    [ -n "$GW_HOST_KEYS" ] || { ALT_WHY="Telepy sent no gateway host keys to pin for another client"; return 1; }
    # Who this device is.
    kc_o="$SSH_DIR/telepy_tunnel_ed25519"; kc_d="$SSH_DIR/telepy_tunnel_dropbear"; kc_kind=none; ID_PUB=""
    if [ -f "$kc_o" ]; then
        ID_PUB=$(id_pub_openssh "$kc_o"); kc_kind=openssh
        [ -n "$ID_PUB" ] || { ALT_WHY="the device's key $kc_o cannot be read"; return 1; }
    fi
    if [ -f "$kc_d" ]; then
        have dropbearkey || { ALT_WHY="$kc_d cannot be read without dropbearkey"; return 1; }
        kc_dpub=$(id_pub_dropbear "$kc_d")
        [ -n "$kc_dpub" ] || { ALT_WHY="the device's key $kc_d cannot be read"; return 1; }
        if [ -n "$ID_PUB" ]; then
            [ "$kc_dpub" = "$ID_PUB" ] || { ALT_WHY="$kc_o and $kc_d hold two different keys, so which one Telepy knows this device by is not clear"; return 1; }
            kc_kind=both
        else
            ID_PUB=$kc_dpub; kc_kind=dropbear
        fi
    fi
    if [ "$kc_kind" = dropbear ]; then
        ALT_WHY="the built-in client is not tried (this device's key is in Dropbear format, which dbclient keeps as it is)"
    elif builtin_takes_over "$kc_o"; then
        KEEPALIVE_WHY="OpenSSH's ServerAliveInterval misfires on this machine ($kc_first), so the built-in client runs the tunnel: it keeps its own 30 s keepalive (handshake completed over the ${GW_WAY:-ssh} port)"
        return 0
    fi
    # dbclient.
    if [ -z "$DB_BIN" ]; then ALT_WHY="$ALT_WHY; no dbclient"; return 1; fi
    if ! dbclient_usable "$kc_kind" "$kc_o"; then ALT_WHY="$ALT_WHY; $DB_WHY"; return 1; fi
    CLIENT=dbclient; SSH_BIN=$DB_BIN; CLIENT_DESC=$DB_DESC
    probe_gateway ""
    if [ "$GW_PROBE" = ok ]; then
        KEEPALIVE="ssh (-K 30)"
        KEEPALIVE_WHY="OpenSSH's ServerAliveInterval misfires on this machine ($kc_first), so dbclient runs the tunnel: it keeps the link alive with its own -K 30"
        KEY_SWITCHED=1
        return 0
    fi
    ALT_WHY="$ALT_WHY; $DB_DESC did not complete a handshake ($GW_PROBE: $(gw_last))"
    use_openssh
    return 1
}
# --- when OpenSSH is only a package ---------------------------------------------------------------------------
# OpenWrt: /rom is the firmware itself, and sysupgrade puts back files, never packages. A tunnel that runs a package's
# ssh is kept by the upgrade and then has no client. Asked about the file behind the name: /usr/bin/ssh is in every
# firmware, as a link to Dropbear. (ROM_DIR is only ever set by tests.)
from_a_package() {
    fp_file=$(readlink -f "$1" 2>/dev/null) || fp_file=$1
    [ -d "${ROM_DIR:-/rom}/bin" ] && { [ ! -e "${ROM_DIR:-/rom}$fp_file" ] || [ -L "${ROM_DIR:-/rom}$fp_file" ]; }
}
# The built-in client, a file of the install itself, takes such an OpenSSH's place, with the same key file. Anything in
# the way leaves OpenSSH as it was (it just passed the gateway probe): 1, and ALT_WHY says what.
package_client() {
    ALT_WHY=""; ID_PUB=""
    pc_key="$SSH_DIR/telepy_tunnel_ed25519"
    [ -n "$GW_HOST_KEYS" ] || { ALT_WHY="Telepy sent no gateway host keys to pin for another client"; return 1; }
    # A jump host or extra arguments added by hand are OpenSSH's: they would be lost, and may be the only way out.
    for pc_f in "$SSH_DIR"/telepy-*.install; do
        if grep -q '^CLIENT=openssh$' "$pc_f" 2>/dev/null && grep -qE '^(ARG|PROXY_COMMAND|PROXY_JUMP)=.' "$pc_f"; then
            ALT_WHY="$pc_f has lines of its own for OpenSSH"; return 1
        fi
    done
    if [ -f "$pc_key" ]; then
        ID_PUB=$(id_pub_openssh "$pc_key")
        [ -n "$ID_PUB" ] || { ALT_WHY="the device's key $pc_key cannot be read"; return 1; }
    fi
    builtin_takes_over "$pc_key" || return 1
    KEEPALIVE_WHY="handshake completed over the ${GW_WAY:-ssh} port; the built-in client sends an SSH keepalive after 30 s without traffic"
}

# Whether dbclient could run this device's tunnel as the same device ($1 = none | openssh | dropbear | both, $2 = the
# OpenSSH-format key): its options, its key tool, the key, and the account's known_hosts (read only).
# 1 = not usable, DB_WHY says why.
dbclient_usable() {
    DB_WHY=""
    "$DB_BIN" -o help 2>&1 | grep -q 'ExitOnForwardFailure' || { DB_WHY="$DB_DESC has no ExitOnForwardFailure option"; return 1; }
    "$DB_BIN" -h 2>&1 | grep -q -- '-K <keepalive>' || { DB_WHY="$DB_DESC has no -K keepalive option"; return 1; }
    "$DB_BIN" -h 2>&1 | grep -q -- '-R <' || { DB_WHY="$DB_DESC was built without remote port forwarding"; return 1; }
    have dropbearkey || { DB_WHY="dropbearkey is missing"; return 1; }
    du_t="$TMP/key-check"
    rm -f "$du_t"
    case "$1" in
        none)
            # A new device: dbclient's key will be ed25519, which some small Dropbear builds leave out.
            dropbearkey -t ed25519 -f "$du_t" >/dev/null 2>&1 || { rm -f "$du_t"; DB_WHY="this dropbearkey cannot make an ed25519 key"; return 1; }
            rm -f "$du_t" ;;
        openssh)
            # Known by its OpenSSH-format key, which dbclient cannot read: dropbearconvert has to give the same key.
            have dropbearconvert || { DB_WHY="this device's key is in OpenSSH format, which dbclient cannot read, and dropbearconvert is not here to convert it (install it: $(pkg_hint dropbearconvert), then run this again to keep the device and use dbclient's keepalive)"; return 1; }
            dropbearconvert openssh dropbear "$2" "$du_t" >/dev/null 2>&1 || { rm -f "$du_t"; DB_WHY="dropbearconvert could not convert $2"; return 1; }
            [ "$(id_pub_dropbear "$du_t")" = "$ID_PUB" ] || { rm -f "$du_t"; DB_WHY="dropbearconvert gave another key for $2"; return 1; }
            rm -f "$du_t" ;;
    esac
    # dbclient pins the gateway in the account's own ~/.ssh/known_hosts, by host name only: it must be readable, it must
    # take the lines, and another key of the same kind for that name there would stop the join after the token is used.
    du_kh="$TARGET_HOME/.ssh/known_hosts"
    if [ -L "$du_kh" ] && [ ! -e "$du_kh" ]; then
        DB_WHY="$du_kh is a link to nothing"; return 1
    elif [ ! -e "$du_kh" ]; then
        if [ -d "$TARGET_HOME/.ssh" ]; then [ -w "$TARGET_HOME/.ssh" ] || { DB_WHY="$TARGET_HOME/.ssh does not take a known_hosts file"; return 1; }
        else [ -w "$TARGET_HOME" ] || { DB_WHY="$TARGET_HOME does not take a .ssh folder"; return 1; }; fi
    else
        [ -f "$du_kh" ] && [ -r "$du_kh" ] && [ -w "$du_kh" ] || { DB_WHY="$du_kh is not a file that can be read and written"; return 1; }
        du_clash=$(printf '%s\n' "$GW_HOST_KEYS" | while IFS= read -r hk; do
            [ -n "$hk" ] || continue
            have_line=$(kh_line_for "$du_kh" "$GATEWAY_HOST" "${hk%% *}")
            [ -z "$have_line" ] || [ "$have_line" = "$GATEWAY_HOST $hk" ] || printf '%s ' "${hk%% *}"
        done)
        [ -z "$du_clash" ] || { DB_WHY="$du_kh already has a different ${du_clash% } key for $GATEWAY_HOST"; return 1; }
    fi
    return 0
}

# --- the files of the install -----------------------------------------------------------------------------------
# @@telepy_install_lib@@

# @@telepy_join_docker@@

# Why the tunnel did not come up, for the services that keep no log (the loop, launchd): the launcher runs the same
# command once in the foreground, with a time limit and without its -R, so this run can never become the tunnel
# itself (Telepy would count it as connected, and it ends in 20 s). Its output goes to a file in this script's
# temporary directory, not a pipe, so a helper it leaves behind cannot keep this script waiting.
try_once() {
    ( HOME=$TARGET_HOME; export HOME; with_timeout 20 /bin/sh "$LAUNCHER" try ) > "$TMP/said" 2>&1 </dev/null || true
    if [ -s "$TMP/said" ]; then tail -n 15 "$TMP/said"
    else printf '%s\n' "(it printed nothing in 20 s)"; fi
}

# --- what carried this tunnel before this run ---------------------------------------------------------------------
# One rule for all of it: it goes once the new service is in place (ti_in_place), never before, so a start that fails
# leaves exactly what was there; and what this account may not stop is said before anything is started. Until then
# both exist: Telepy lets the new one in when the old one is gone, and its manager keeps it trying. Three things may
# be there:
#   - the same install as another kind of service (a unit where there was a loop): the installer's ti_retire_others;
#   - a loop from before the settings file existed, under the same install id (note_earlier_layout);
#   - an install under the older names, telepy-tunnel-<number>, that connects to this server (note_older_join).
# The same service under the same name is not "before": its manager restarts it in place.
#
# The two kinds of loop keep no pid file. They are known by their processes, the shells that run their file, noted by
# number at the last moment before the new service starts: afterwards the new service's own shell runs a file of the
# same name, and a container's shows on a Linux machine too.

# A join of this tunnel made before the settings file existed left a loop, a wrapper and an uninstall script under the
# same install id. Whether this run meets one is noted before anything is written (the new launcher takes the old
# loop's file name).
EARLIER_LAYOUT=0
EARLIER_LOOP=0
note_earlier_layout() {
    grep -q '^FORMAT=' "$RECORD" 2>/dev/null && return 0
    if [ -f "$RECORD" ] || [ -f "$SSH_DIR/$UNIT.sh" ] || [ -f "$SSH_DIR/$UNIT-ws.sh" ]; then EARLIER_LAYOUT=1; fi
    if earlier_loop_there; then EARLIER_LOOP=1; fi
    return 0
}
# That loop's runner is on this device (the settings are not the settings file's, and the runner's file is there). The
# new launcher takes its name, so this run is one exchange (dj_open): a start that fails puts the runner back, and the
# next run finds the loop again.
earlier_loop_there() {
    grep -q '^FORMAT=' "$RECORD" 2>/dev/null && return 1
    [ -f "$SSH_DIR/$UNIT.sh" ]
}

# An earlier one-command install of this tunnel under the older names (telepy-tunnel-<number>). The number alone does
# not say whose it is: every Telepy server counts from 1, and this device may have a tunnel of the same number to
# another one. So each service file is read, and only those that connect to this server are noted here (nothing is
# changed yet); one that dials another server stays, with a word about it.
OLD=""
OLDER_OURS=""
OLD_KEPT=0
note_older_join() {
    OLD="telepy-tunnel-$TUNNEL_ID"
    [ "$UNIT" != "$OLD" ] || return 0
    for noj_kind in systemd systemd-user launchd:1 launchd:0 loop; do
        older_place "$noj_kind"
        [ -f "$OP_FILE" ] || continue
        # A system file is root's to take away.
        case "$noj_kind" in systemd|launchd:1) [ "$IS_ROOT" -eq 1 ] || continue ;; esac
        older_is_ours "$OP_FILE" || continue
        OLDER_OURS="$OLDER_OURS $noj_kind"
    done
    OLDER_OURS=${OLDER_OURS# }
    return 0
}
# Where the older names put each kind of service ($1: a kind, launchd with :1 for the machine's and :0 for the
# account's): the tunnel's number where the install id is now.
older_place() {
    OP_KIND=${1%%:*}
    case "$1" in
        systemd) OP_NAME="$OLD.service"; OP_FILE="${JOIN_SYS_ROOT:-}/etc/systemd/system/$OP_NAME" ;;
        systemd-user) OP_NAME="$OLD.service"; OP_FILE="$TARGET_HOME/.config/systemd/user/$OP_NAME" ;;
        launchd:1) OP_NAME="com.telepy.tunnel.$TUNNEL_ID"; OP_FILE="/Library/LaunchDaemons/$OP_NAME.plist" ;;
        launchd:0) OP_NAME="com.telepy.tunnel.$TUNNEL_ID"; OP_FILE="$TARGET_HOME/Library/LaunchAgents/$OP_NAME.plist" ;;
        loop) OP_NAME="$SSH_DIR/$OLD.sh"; OP_FILE=$OP_NAME ;;
    esac
}

# The runner files of the loops that keep no pid file, one a line.
earlier_runners() {
    [ "$EARLIER_LOOP" -eq 0 ] || printf '%s\n' "$SSH_DIR/$UNIT.sh"
    case " $OLDER_OURS " in *" loop "*) printf '%s\n' "$SSH_DIR/$OLD.sh" ;; esac
    return 0
}
SEL_OTHERS="an earlier loop of this tunnel is still running and this account may not stop it (it was installed with sudo). Run this again with sudo."
# At the last moment before the new service starts (the installer calls this once every file is written and checked):
# the processes of those loops, by number, each with its runner. Nothing is stopped. A loop of another account (the
# join was run with sudo then, and without now) is the reason to stop here: a second client next to it would fight it
# for the tunnel, and it goes on carrying it.
note_earlier_loops() {
    : > "$TMP/earlier_pids"
    earlier_runners > "$TMP/earlier_runners"
    [ -s "$TMP/earlier_runners" ] || return 0
    nel_all=$(ti_procs) || nel_all=""
    if [ -z "$nel_all" ]; then
        TI_ERROR="this machine's processes cannot be listed (no /proc, and no ps that prints command lines), so a loop of this tunnel from an earlier install cannot be told from the new service. Stop it by hand (its file: $(head -n 1 "$TMP/earlier_runners")), then run this again."
        return 1
    fi
    while IFS= read -r nel_r; do
        for nel_p in $(printf '%s\n' "$nel_all" | ti_shells_of "$nel_r"); do
            if ! kill -0 "$nel_p" 2>/dev/null; then
                # Ended meanwhile, or another account's.
                ti_procs | ti_shells_of "$nel_r" | grep -qx "$nel_p" || continue
                TI_ERROR=$SEL_OTHERS
                return 1
            fi
            printf '%s %s\n' "$nel_p" "$nel_r" >> "$TMP/earlier_pids"
        done
    done < "$TMP/earlier_runners"
    return 0
}
# The new service is in place: those loops end, each shell with what it had started. The shell is held still first, so
# that it starts no client between the look at its children and its own end (a client started then would be left
# with nobody to end it); a held process takes the signal when it is let go.
retire_earlier_loops() {
    [ -s "$TMP/earlier_pids" ] || return 0
    # In a shell of its own that no signal ends: a run interrupted between the hold and the letting go would leave a
    # shell held for good.
    (
        trap '' HUP INT TERM
        while read -r rel_p rel_r; do
            kill -s STOP "$rel_p" 2>/dev/null || continue
            rel_all=$(ti_procs) || rel_all=""
            # Still that loop, not a number given to something else since.
            if printf '%s\n' "$rel_all" | ti_shells_of "$rel_r" | grep -qx "$rel_p"; then
                kill "$rel_p" 2>/dev/null || true
                for rel_c in $(printf '%s\n' "$rel_all" | awk -v p="$rel_p" '$2 == p { print $1 }'); do kill "$rel_c" 2>/dev/null || true; done
            fi
            kill -s CONT "$rel_p" 2>/dev/null || true
        done < "$TMP/earlier_pids"
    ) || true
    : > "$TMP/earlier_pids"
    return 0
}
# The @reboot line of such a loop is in the crontab of the account that ran that join, which is this one's when it is
# run the same way.
drop_cron_line() {
    have crontab || return 0
    crontab -l 2>/dev/null | grep -qF -- "$1" || return 0
    crontab -l 2>/dev/null | grep -vF -- "$1" | crontab - 2>/dev/null || true
}
# The new service is in place: the install under the older names goes, each service the way its kind is stopped
# (ti_stop_service, the one place that knows), then its loop's file and line and the files that only it used. The
# shared ~/.ssh/telepy_known_hosts stays (other tools may use it).
retire_older_join() {
    [ -n "$OLDER_OURS" ] || return 0
    roj_service=$TI_SERVICE; roj_name=$TI_NAME; roj_file=$TI_FILE
    for roj_kind in $OLDER_OURS; do
        older_place "$roj_kind"
        if [ "$OP_KIND" = loop ]; then
            drop_cron_line "$OP_FILE"
            rm -f "$OP_FILE" "$SSH_DIR/$OLD.log"
        else
            TI_SERVICE=$OP_KIND; TI_NAME=$OP_NAME; TI_FILE=$OP_FILE
            ti_stop_service
            [ "$OP_KIND" != launchd ] || rm -f "$TARGET_HOME/Library/Logs/$OLD.log"
        fi
    done
    TI_SERVICE=$roj_service; TI_NAME=$roj_name; TI_FILE=$roj_file
    # The helpers have only the number in their names: they stay while a service that was kept may use them.
    [ "$OLD_KEPT" -eq 1 ] || rm -f "$SSH_DIR/telepy-uninstall-$TUNNEL_ID.sh" "$SSH_DIR/telepy-ws-$TUNNEL_ID.py" "$SSH_DIR/telepy-ws-$TUNNEL_ID.sh"
    say "removed the earlier install of this tunnel ($OLD)"
    return 0
}
# Before the settings are written: what is on the device now. Nothing is changed. Whether a service of the new one's
# kind and name is there already decides what a failed start takes away again (join_undo).
STARTING=0
NEW_WAS_THERE=1
LOOP_BEFORE=""
join_before_start() {
    note_older_join
    note_earlier_layout
    TI_BEFORE_START=note_earlier_loops
    TI_COMMIT=join_commit
    # (A container's own exchange takes back what it started.)
    if [ "$IN_CONTAINER" -eq 0 ]; then
        ti_place || die "$TI_ERROR"
        ti_found || NEW_WAS_THERE=0
        # The loop the pid file names now, if any: one it names later is this run's.
        LOOP_BEFORE=$(cat "$(ti_base).pid" 2>/dev/null) || LOOP_BEFORE=""
    fi
    return 0
}
# The settings are complete: install and start. STARTING is 1 from here until the new service is in place (join_commit
# ends it there, before it touches anything that ran before): an end of the run in between goes through join_undo.
# From there on the run is not interrupted until what ran before is retired.
join_start() {
    STARTING=1
    ti_install || die "$TI_ERROR"
    # An exchange that is still open: the new service is not in place (a loop whose supervisor never appeared), and its
    # files are about to go back.
    [ "$DJ_OPEN" -eq 0 ] || die "the tunnel's new service did not start, so what carried the tunnel before was left running and its files are put back. Nothing was replaced; run this again."
    STARTING=0
    ti_in_place || warn "the tunnel's background loop has not started. To see what its command prints: sh $LAUNCHER try; then run this again. An install of this tunnel under other names, if there is one, was not touched."
    return 0
}
# A start that did not get the new service in place leaves the device as it was. A service this run made goes (one
# that was there before under that name stays: it was restarted in place); a loop this run started while an exchange
# is open goes too, since it reads files that are about to go back (the pid file names another one than before the
# run); then the exchange puts the files back (dj_undo). In a shell of its own: whatever happens there, the files go
# back.
join_undo() {
    if [ "$STARTING" -eq 1 ]; then
        STARTING=0
        if [ "$NEW_WAS_THERE" -eq 0 ]; then ( ti_stop_service ) >/dev/null 2>&1 || true
        elif [ "$DJ_OPEN" -eq 1 ] && [ "$TI_SERVICE" = loop ]; then ( ju_p=$(cat "$(ti_base).pid" 2>/dev/null); [ "$ju_p" != "$LOOP_BEFORE" ] && ti_is_loop "$ju_p" && kill "$ju_p" ) >/dev/null 2>&1 || true
        fi
    fi
    dj_undo
}
# Called by the installer once the service is started. Only when it is in place is the exchange over (dj_done: the
# copy of what was there goes) and does what carried the tunnel before go. Otherwise nothing is touched, and the run
# ends by putting things back (join_undo).
join_commit() {
    ti_in_place || return 0
    # The point of no return: from here the new service is the tunnel's, and nothing interrupts the rest (a hangup is
    # ignored since the registration; join_signals, after the install, puts the others back). Cut half-way, a loop
    # from before the settings file would be left with settings that no longer tell it apart.
    trap '' HUP INT TERM
    STARTING=0
    dj_done
    retire_earlier_loops
    remove_earlier_layout
    retire_older_join
}
# The earlier layout's own files go with its loop: its wrapper is what the old service runs through until then. Its
# @reboot line goes too when the new service is not a loop (the launcher has the old runner's name, and cron would
# start a second client next to the service manager's).
remove_earlier_layout() {
    [ "$EARLIER_LAYOUT" -eq 1 ] || return 0
    rm -f "$SSH_DIR/$UNIT-ws.sh" "$SSH_DIR/$UNIT-uninstall.sh" "$SSH_DIR/$UNIT.log" "$TARGET_HOME/Library/Logs/$UNIT.log"
    [ "$TI_SERVICE" = loop ] || drop_cron_line "$SSH_DIR/$UNIT.sh"
    return 0
}

# A service of this machine's system manager (a system unit, an init script, a LaunchDaemon) that runs a Telepy tunnel
# with this key to this server (its host and port): only root can replace or stop it, so a run without root must not
# install a second, user-level copy next to it (the two would fight over the tunnel). Prints the file found. The
# service file is read, and the settings file next to the launcher it starts (the settings layout keeps the values
# there). Whole values only: another port of the same host, a longer host name or a key path with a suffix is
# another thing. JOIN_SYS_ROOT is only ever set by tests (a folder standing in for /).
system_service_with_key() {
    for ss_f in "${JOIN_SYS_ROOT:-}"/etc/systemd/system/telepy*.service "${JOIN_SYS_ROOT:-}"/lib/systemd/system/telepy*.service "${JOIN_SYS_ROOT:-}"/usr/lib/systemd/system/telepy*.service "${JOIN_SYS_ROOT:-}"/etc/init.d/telepy* "${JOIN_SYS_ROOT:-}"/Library/LaunchDaemons/com.telepy*.plist; do
        [ -f "$ss_f" ] && [ -r "$ss_f" ] || continue
        ss_text=$(cat "$ss_f" 2>/dev/null)
        for ss_k in "$SSH_DIR/telepy_tunnel_ed25519" "$SSH_DIR/telepy_tunnel_dropbear"; do
            [ -f "$ss_k" ] || continue
            if ss_mine "$ss_text" "$ss_k"; then printf '%s\n' "$ss_f"; return 0; fi
            # The settings layout: the service file starts a launcher, whose settings hold the values.
            for ss_l in $(printf '%s\n' "$ss_text" | grep -o '/[^ "<>]*/telepy-[a-z0-9]*\.sh' | sort -u); do
                ss_c="${ss_l%.sh}.install"
                [ -r "$ss_c" ] || continue
                if grep -qxF "GATEWAY_HOST=$GATEWAY_HOST" "$ss_c" && grep -qxF "GATEWAY_PORT=$GATEWAY_PORT" "$ss_c" && grep -qxF "KEY=$ss_k" "$ss_c"; then
                    printf '%s\n' "$ss_f"; return 0
                fi
            done
        done
    done
    return 1
}
# @@telepy_ssh_words@@
# The earlier layout: the whole ssh / dbclient / built-in client command is in the service file (a unit's line, a
# script, a plist's strings). It is this server's when one of its destinations (user@host, the built-in client's
# --server host:port) is this host, one of the ports it names is this port, and one of its keys is this key, each as
# a whole value (ssh_facts reads them).
ss_mine() {
    ss_facts=$(ssh_facts "$1")
    ss_dials "$ss_facts" || return 1
    facts_of identity "$ss_facts" | grep -qxF -- "$2"
}
# The facts ($1) name this server: its host and its port.
ss_dials() {
    { facts_of dest "$1" | sed 's/^[^@]*@//'; facts_of server "$1" | sed 's/:[0-9]*$//'; } | grep -qxF -- "$GATEWAY_HOST" || return 1
    { facts_of port "$1"; facts_of server "$1" | sed -n "s/^.*:\([0-9][0-9]*\)\$/\1/p"; } | grep -qxF -- "$GATEWAY_PORT"
}
# Files this run created go again when Telepy refuses the registration outright (a rejoin for another tunnel, a key
# in use): nothing of a refused run stays on the device. Never on a lost answer or a server error, where the
# registration may have gone through.
drop_new_key() {
    [ "$KEY_NEW" -eq 1 ] && rm -f "$KEY"
    [ "$PUB_NEW" -eq 1 ] && rm -f "$KEY.pub"
    [ "$KEY_NEW$PUB_NEW" = 00 ] || say "removed the key this run had created ($KEY)"
    return 0
}

# Does this older service file ($1) connect to this server. The host keys pinned for it decide when there are any: they
# still fit when the server moved, and tell two servers apart that share an address (their web ports differ). Without
# them its address does. When not, it is kept, with a word about it.
older_is_ours() {
    oi_facts=$(ssh_facts "$(cat "$1" 2>/dev/null)")
    oi_pins=$(for oi_f in $(facts_of known_hosts "$oi_facts"); do
        for oi_a in $(facts_of alias "$oi_facts"); do awk -v a="$oi_a" '$1 == a && NF > 2 { print $2, $3 }' "$oi_f" 2>/dev/null; done
    done)
    if [ -n "$oi_pins" ] && [ -n "$GW_HOST_KEYS" ]; then
        printf '%s\n' "$GW_HOST_KEYS" | awk '{ print $1, $2 }' > "$TMP/older_keys"
        if printf '%s\n' "$oi_pins" | grep -qxF -f "$TMP/older_keys"; then return 0; fi
    elif ss_dials "$oi_facts"; then
        return 0
    fi
    OLD_KEPT=1
    oi_to=$({ facts_of dest "$oi_facts"; facts_of server "$oi_facts"; } | head -n 1)
    if [ -n "$oi_to" ]; then oi_to="connects to $oi_to, not to this Telepy"; else oi_to="does not say that it connects to this Telepy"; fi
    oi_how="$1"
    [ ! -f "$SSH_DIR/telepy-uninstall-$TUNNEL_ID.sh" ] || oi_how="$1, or run sh $SSH_DIR/telepy-uninstall-$TUNNEL_ID.sh"
    warn "$1 has this tunnel's number but $oi_to: left alone. If it is this Telepy's after all (under an earlier address), remove it ($oi_how); otherwise nothing needs to be done."
    return 1
}

# One join at a time in a key folder. Two that ran at the same moment shared the key one of them had just made, and when
# Telepy refused that one, its cleaning up took the key the other had registered with. The lock is a file with the
# process in it, put in place with `ln` (which never replaces one); it is held from before the key is looked for until
# the service runs, and goes with the run. One left by a run that was killed is recognised: a process is its number
# and its start time, so a number used again after a reboot does not count.
join_mark() {
    if [ -r "/proc/$1/stat" ]; then jm=$(sed 's/^.*) //' "/proc/$1/stat" 2>/dev/null | cut -d' ' -f20)
    # (In one language and one time zone: two terminals of a Mac write the same start time in two ways.)
    else jm=$(LC_ALL=C TZ=UTC0 ps -o lstart= -p "$1" 2>/dev/null | tr -s ' ' '_'); fi
    [ -z "$jm" ] || printf '%s %s' "$1" "$jm"
}
JOIN_LOCK=""
# The key folder, the account's own at once (with sudo it is made by root): a refused run must not leave it root's.
own_ssh_dir() {
    mkdir -p "$SSH_DIR"
    chmod 700 "$SSH_DIR"
    if [ "$IS_ROOT" -eq 1 ]; then
        case "$SSH_DIR" in "$TARGET_HOME"/*) chown "$TARGET_USER:$TARGET_GROUP" "$SSH_DIR" 2>/dev/null || true ;; esac
    fi
}
join_lock() {
    # This script's own number, asked in a line of its own: inside another $( ) it would be that subshell's.
    jl_pid=$(exec sh -c 'echo "$PPID"')
    jl_me=$(join_mark "$jl_pid")
    # A machine that cannot tell processes apart goes on without.
    [ -n "$jl_me" ] || return 0
    jl_file="$SSH_DIR/telepy-join.lock"
    jl_new="$jl_file.${jl_me%% *}"
    JOIN_LOCK=$jl_file
    printf '%s\n' "$jl_me" > "$jl_new" && chmod 644 "$jl_new" || die "cannot write in $SSH_DIR"
    jl_turns=0
    jl_odd=0
    until ln "$jl_new" "$jl_file" 2>/dev/null; do
        jl_who=$(cat "$jl_file" 2>/dev/null) || jl_who=""
        if [ -z "$jl_who" ]; then
            # Gone since, or a file system without links: tried again a few times, then without the lock.
            jl_odd=$((jl_odd + 1))
            [ "$jl_odd" -lt 5 ] || { rm -f "$jl_new"; JOIN_LOCK=""; return 0; }
        elif [ "$(join_mark "${jl_who%% *}")" != "$jl_who" ]; then
            # Its run is over. Moved away, not deleted: another join may have put its own there meanwhile.
            mv "$jl_file" "$jl_new.old" 2>/dev/null || true
            [ "$(cat "$jl_new.old" 2>/dev/null)" = "$jl_who" ] || ln "$jl_new.old" "$jl_file" 2>/dev/null || true
            rm -f "$jl_new.old"
            continue
        elif [ "$jl_turns" -ge "${JOIN_LOCK_TURNS:-90}" ]; then
            die "another join is still running on this machine (process ${jl_who%% *}). Nothing was registered: run this again when it is done."
        else
            [ "$jl_turns" -gt 0 ] || say "another join is running on this machine (process ${jl_who%% *}); waiting for it to finish"
            jl_turns=$((jl_turns + 1))
        fi
        sleep 2
    done
    rm -f "$jl_new"
}
join_unlock() {
    [ -n "$JOIN_LOCK" ] || return 0
    rm -f "$jl_new" "$jl_new.old"
    if [ "$(cat "$JOIN_LOCK" 2>/dev/null)" = "$jl_me" ]; then rm -f "$JOIN_LOCK"; fi
    JOIN_LOCK=""
}

# What a signal does to the run: it ends it, through the EXIT trap's cleaning up. Set at the start, and again once the
# service is installed: from the registration to there a hangup is ignored, and a container's start ignores all three.
join_signals() { trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; }

# ==================================================================================================================
main() {
    TOKEN=""
    TOKEN_FILE=""
    CHECK_ONLY=0
    YES=0
    TARGET_USER=""
    SSH_PORT=""
    SSH_HOST=""
    AUTH_KEYS_OPT=""
    CLIENT_OPT=""
    SERVICE_OPT=""
    NAME=""
    COMPAT_OPT=auto
    # 預設自動（2026-12-10 起每個入口都一樣）；--via-ssh 只走 SSH 的 port。/ Automatic by default; --via-ssh = the SSH port only.
    VIA_WEB=2
    CARRIER_OPT=auto
    SSH_DIR_OPT=""
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --token|--token-file|--user|--ssh-port|--ssh-host|--authorized-keys|--client|--service|--name|--ssh-dir|--carrier)
                [ "$#" -ge 2 ] || die "$1 needs a value"
                case "$1" in
                    --token) TOKEN=$2 ;;
                    --token-file) TOKEN_FILE=$2 ;;
                    --carrier) CARRIER_OPT=$2 ;;
                    --user) TARGET_USER=$2 ;;
                    --ssh-port) SSH_PORT=$2 ;;
                    --ssh-host) SSH_HOST=$2 ;;
                    --authorized-keys) AUTH_KEYS_OPT=$2 ;;
                    --client) CLIENT_OPT=$2 ;;
                    --service) SERVICE_OPT=$2 ;;
                    --name) NAME=$2 ;;
                    --ssh-dir) SSH_DIR_OPT=$2 ;;
                esac
                shift 2 ;;
            --token=*) TOKEN=${1#*=}; shift ;;
            --token-file=*) TOKEN_FILE=${1#*=}; shift ;;
            --user=*) TARGET_USER=${1#*=}; shift ;;
            --ssh-port=*) SSH_PORT=${1#*=}; shift ;;
            --ssh-host=*) SSH_HOST=${1#*=}; shift ;;
            --authorized-keys=*) AUTH_KEYS_OPT=${1#*=}; shift ;;
            --client=*) CLIENT_OPT=${1#*=}; shift ;;
            --service=*) SERVICE_OPT=${1#*=}; shift ;;
            --name=*) NAME=${1#*=}; shift ;;
            --ssh-dir=*) SSH_DIR_OPT=${1#*=}; shift ;;
            --carrier=*) CARRIER_OPT=${1#*=}; shift ;;
            --check) CHECK_ONLY=1; shift ;;
            --yes|-y) YES=1; shift ;;
            --no-service) SERVICE_OPT=loop; shift ;;
            --compat-no-server-alive) COMPAT_OPT=force; shift ;;
            --no-compat) COMPAT_OPT=never; shift ;;
            --via-web) VIA_WEB=1; shift ;;
            --via-ssh) VIA_WEB=0; shift ;;
            --auto) VIA_WEB=2; shift ;;
            -h|--help) usage; exit 0 ;;
            *) die "unknown option: $1 (see --help)" ;;
        esac
    done

    # --token-file: the token from a file (Telepy running the join for you puts it there), read once and removed, so it
    # is never on a command line.
    # --check changes nothing, the token file included: it is neither read nor removed then.
    if [ -n "$TOKEN_FILE" ] && [ "$CHECK_ONLY" -eq 0 ]; then
        [ -z "$TOKEN" ] || die "--token and --token-file can't be used together"
        # A link is refused: run with sudo, root would read its target but remove only the link.
        [ ! -L "$TOKEN_FILE" ] || die "the token file $TOKEN_FILE is a symbolic link; give the file itself"
        [ -f "$TOKEN_FILE" ] && [ -r "$TOKEN_FILE" ] || die "cannot read the token file $TOKEN_FILE"
        TOKEN=$(head -n 1 "$TOKEN_FILE") || die "cannot read the token file $TOKEN_FILE"
        TOKEN=$(printf '%s' "$TOKEN" | tr -d '\r')
        rm -f "$TOKEN_FILE" || warn "could not remove the token file $TOKEN_FILE; remove it yourself"
    fi
    case "$TOKEN" in
        "") [ "$CHECK_ONLY" -eq 1 ] || die "missing --token (copy the whole command from Telepy, or run with --check first)" ;;
        *[!A-Za-z0-9_-]*) die "the token looks wrong; copy the whole command from Telepy again" ;;
    esac
    # Asking about this command: the token in a POST body, never in the URL.
    TOKEN_BODY=$(printf '{"token":"%s"}' "$TOKEN")
    case "$NAME" in *[!A-Za-z0-9._-]*) die "--name may only use letters, digits, '.', '_' and '-'" ;; esac
    case "$SSH_PORT" in ""|*[!0-9]*) [ -z "$SSH_PORT" ] || die "--ssh-port must be a number" ;; esac
    case "$SSH_HOST" in *[!A-Za-z0-9.:_-]*) die "--ssh-host must be an address" ;; esac
    case "$CLIENT_OPT" in ""|openssh|builtin|dbclient) ;; *) die "--client must be openssh, builtin or dbclient" ;; esac
    case "$SERVICE_OPT" in ""|procd|systemd|launchd|loop|docker|compose) ;; *) die "--service must be procd, systemd, launchd, loop, docker or compose" ;; esac
    IN_CONTAINER=0
    case "$SERVICE_OPT" in docker|compose)
        IN_CONTAINER=1
        case "$CLIENT_OPT" in ""|builtin) ;; *) die "--service $SERVICE_OPT runs the tunnel with the built-in client; leave --client out" ;; esac
        # --client builtin would be fetched for this machine; the container has its own.
        CLIENT_OPT="" ;;
    esac
    case "$CARRIER_OPT" in auto|binary|python) ;; *) die "--carrier must be auto, binary or python" ;; esac

    TMP=""
    if [ "$IN_CONTAINER" -eq 1 ]; then
        # Files in it are mounted into containers: the home folder is what every engine can see (Colima shares only that,
        # and /tmp may be noexec), and its path has no characters a mount cannot carry.
        case "${HOME:-}" in ""|*[!A-Za-z0-9._/-]*) ;; *) TMP=$(mktemp -d "$HOME/.telepy-join.XXXXXX" 2>/dev/null) || TMP="" ;; esac
    fi
    [ -n "$TMP" ] || TMP=$(mktemp -d 2>/dev/null || mktemp -d -t telepy-join) || die "cannot create a temporary directory"
    chmod 700 "$TMP"
    # The installer's temporary settings folder too, when the join ends before ti_install cleans it.
    # A start that did not get to its end is undone (join_undo). Interrupted = ended, through the same door.
    # A second signal must not cut the cleaning up short.
    trap 'trap "" HUP INT TERM; drop_test_key || :; join_undo || :; join_unlock || :; rm -rf "$TMP" || :; [ -z "${TI_TMP:-}" ] || rm -rf "$TI_TMP" || :' EXIT
    join_signals
    SELF_CHECK=""
    self_check "$0"

    # ---------------------------------------------------------------------------------------------------------
    step "What this machine has"
    OS=$(uname -s)
    ARCH=$(uname -m 2>/dev/null || echo unknown)
    if [ -f /etc/openwrt_release ]; then
        DISTRO="OpenWrt $(sed -n "s/^DISTRIB_RELEASE='\(.*\)'$/\1/p" /etc/openwrt_release | head -n 1)"
    elif [ "$OS" = Darwin ]; then
        DISTRO="macOS $(sw_vers -productVersion 2>/dev/null || true)"
    elif [ -r /etc/os-release ]; then
        DISTRO=$(sed -n 's/^PRETTY_NAME="\{0,1\}\([^"]*\)"\{0,1\}$/\1/p' /etc/os-release | head -n 1)
    else
        DISTRO=$OS
    fi
    # DISTRO is only shown. Every decision below follows what this machine has and how it behaves, never its name.
    SHELL_KIND=sh
    if sh --help 2>&1 | head -n 1 | grep -q BusyBox; then
        SHELL_KIND="ash ($(sh --help 2>&1 | head -n 1 | sed 's/ multi-call.*//; s/ (.*//'))"
    elif [ -n "${BASH_VERSION:-}" ]; then SHELL_KIND="bash $BASH_VERSION"
    elif sh --version 2>/dev/null | head -n 1 | grep -qi bash; then SHELL_KIND="bash (as sh)"
    elif [ -f /etc/debian_version ] && [ "$(readlink -f /bin/sh 2>/dev/null)" = /usr/bin/dash ]; then SHELL_KIND=dash
    fi
    note "system: $DISTRO ($OS $ARCH); shell: $SHELL_KIND"
    [ -z "$SELF_CHECK" ] || note "this file: $SELF_CHECK"

    TIMEOUT_BIN=""
    if have timeout; then TIMEOUT_BIN=timeout; elif have gtimeout; then TIMEOUT_BIN=gtimeout; fi
    # Package manager: the "install X" hints, and an SSH server when none answers (offer_fix asks first).
    PKG=""
    for p in opkg apk apt-get dnf yum zypper pacman brew pkg; do
        if have "$p"; then PKG=$p; break; fi
    done
    [ "$PKG" = apt-get ] && PKG=apt
    [ -z "$PKG" ] || note "packages: $PKG (used only for what is missing, and only after asking)"
    HTTP_TOOL=""
    HTTP_POST_FILE=0
    if have curl; then HTTP_TOOL=curl
    elif have wget && wget --help 2>&1 | grep -q -- '--post-data'; then HTTP_TOOL=wget
    elif have uclient-fetch; then HTTP_TOOL=uclient-fetch
    elif have wget; then HTTP_TOOL=wget
    fi
    # wget / uclient-fetch that can send a POST body from a file: the token stays off the command line.
    case "$HTTP_TOOL" in
        wget|uclient-fetch) if "$HTTP_TOOL" --help 2>&1 | grep -q -- '--post-file'; then HTTP_POST_FILE=1; fi ;;
    esac
    [ -n "$HTTP_TOOL" ] || die "no HTTP tool found (curl, wget or uclient-fetch): $(pkg_hint curl)"
    # Whoever handed the token over in a file wants it off every command line: a tool that could only send it on its own
    # is not used. (A pasted command has the token on its line already.)
    if [ -n "$TOKEN_FILE" ] && [ "$CHECK_ONLY" -eq 0 ] && [ "$HTTP_TOOL" != curl ] && [ "$HTTP_POST_FILE" -eq 0 ]; then
        die "$HTTP_TOOL has no --post-file, so the join token would be on its command line; nothing was installed. Install curl ($(pkg_hint curl)), or run the command from Telepy yourself"
    fi
    if [ -n "$TIMEOUT_BIN" ]; then note "http: $HTTP_TOOL; timeout: $TIMEOUT_BIN"; else note "http: $HTTP_TOOL; timeout: built-in watchdog"; fi

    # The SSH client that will run the tunnel. "ssh" is not always OpenSSH: stock OpenWrt's /usr/bin/ssh is dbclient.
    # Order: a real OpenSSH, else Telepy's built-in client (telepy-carrier, when Telepy has it for this CPU), else dbclient.
    # An OpenSSH that is only a package on OpenWrt gives way to the built-in client later (package_client), once the
    # gateway answered both.
    CLIENT=""; SSH_BIN=""; CLIENT_DESC=""
    OSSH_BIN=""; OSSH_DESC=""; DB_BIN=""; DB_DESC=""
    for cand in ssh dbclient; do
        have "$cand" || continue
        bin=$(command -v "$cand")
        ver=$("$bin" -V 2>&1 | head -n 1)
        case "$ver" in
            OpenSSH_*)
                [ -n "$OSSH_BIN" ] || { OSSH_BIN=$bin; OSSH_DESC=$(printf '%s' "$ver" | sed 's/,.*//; s/ .*//'); } ;;
            *[Dd]ropbear*)
                # The service must name the dbclient binary itself, never the `ssh` link: installing openssh-client later
                # repoints /usr/bin/ssh, and OpenSSH would then be started with dbclient's options.
                [ -n "$DB_BIN" ] || { DB_BIN=$(command -v dbclient 2>/dev/null || printf '%s' "$bin"); DB_DESC="dbclient $(printf '%s' "$ver" | sed 's/.*v\([0-9.]*\).*/\1/')"; } ;;
        esac
    done
    # The web-port carrier and the built-in client come from the same prebuilt telepy-carrier.
    PYTHON=$(command -v python3 || true)
    CARRIER=""; CARRIER_DESC=""; CARRIER_FACT=none; WS_BIN=""; WS_PY=""; WS_CMD=""; CARRIER_WHY=""
    carrier_target
    case "$CLIENT_OPT" in
        openssh) [ -n "$OSSH_BIN" ] || die "no OpenSSH client found (ssh -V does not say OpenSSH): $(pkg_hint openssh)"
                 CLIENT=openssh ;;
        dbclient) [ -n "$DB_BIN" ] || die "no dbclient found: $(pkg_hint dropbear)"
                  CLIENT=dbclient ;;
        builtin) builtin_client || die "--client builtin: $CARRIER_WHY" ;;
        *)
            # OpenSSH counts only with its own ssh-keygen: OpenWrt packages the two apart, and there the name may be Dropbear's.
            if [ -n "$OSSH_BIN" ] && openssh_keygen; then CLIENT=openssh
            elif builtin_client; then :
            elif [ -n "$DB_BIN" ]; then
                note "the built-in client is not available ($CARRIER_WHY); trying dbclient"
                CLIENT=dbclient
            elif [ -n "$OSSH_BIN" ]; then CLIENT=openssh
            else
                die "no SSH client: no OpenSSH, no built-in client ($CARRIER_WHY) and no dbclient. Install one ($(pkg_hint openssh)), or ask the Telepy admin to make telepy-carrier available (telepy-server fetch-carriers)."
            fi ;;
    esac
    case "$CLIENT" in
        openssh) SSH_BIN=$OSSH_BIN; CLIENT_DESC=$OSSH_DESC ;;
        dbclient) SSH_BIN=$DB_BIN; CLIENT_DESC=$DB_DESC ;;
    esac
    case "$CLIENT" in
        openssh)
            # Every option the tunnel will use must be accepted by this build (-G parses without connecting).
            if "$SSH_BIN" -G -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 -o BatchMode=yes -o IdentitiesOnly=yes \
                -o StrictHostKeyChecking=yes -o UserKnownHostsFile=/dev/null -o HostKeyAlias=telepy-x -o TCPKeepAlive=yes -p 22 -R 0:localhost:22 telepy@example.invalid >/dev/null 2>&1; then
                note "ssh client: $CLIENT_DESC at $SSH_BIN (all options accepted)"
            else
                warn "$SSH_BIN ($CLIENT_DESC) did not accept the tunnel options with -G; a very old OpenSSH may still work, but this is unverified"
                note "ssh client: $CLIENT_DESC at $SSH_BIN (options NOT verified)"
            fi
            openssh_keygen || die "OpenSSH's ssh-keygen is missing ($(pkg_hint openssh))$([ "$IN_CONTAINER" -eq 1 ] || printf ', or run with --client builtin')" ;;
        builtin)
            why="no OpenSSH client here"
            [ -z "$OSSH_BIN" ] || why="OpenSSH's client is here without its ssh-keygen"
            [ -z "$DB_BIN" ] || why="$why; it comes before $DB_DESC"
            [ "$CLIENT_OPT" != builtin ] || why="--client builtin"
            note "ssh client: built-in, $CARRIER_DESC ($why): it speaks SSH to Telepy itself, pins the gateway's host keys and forwards Telepy's connections to this machine's SSH server"
            if openssh_keygen; then note "key tool: ssh-keygen"; else note "key tool: telepy-carrier keygen (no OpenSSH ssh-keygen here)"; fi ;;
        dbclient)
            # dbclient ignores unknown -o options and still exits 0, so the capability list (-o help) decides, not the exit code.
            dbclient -o help 2>&1 | grep -q 'ExitOnForwardFailure' || die "$SSH_BIN ($CLIENT_DESC) has no ExitOnForwardFailure option (Dropbear 2016.73 or newer is needed)"
            "$SSH_BIN" -h 2>&1 | grep -q -- '-K <keepalive>' || die "$SSH_BIN ($CLIENT_DESC) has no -K keepalive option"
            "$SSH_BIN" -h 2>&1 | grep -q -- '-R <' || die "$SSH_BIN ($CLIENT_DESC) was built without remote port forwarding"
            have dropbearkey || die "dropbearkey is missing ($(pkg_hint dropbear))"
            note "ssh client: $CLIENT_DESC at $SSH_BIN (has -R, -K, ExitOnForwardFailure; host key via ~/.ssh/known_hosts)" ;;
    esac
    # The web-port carrier: which ones this machine could use (the download happens once the gateway is known). The
    # built-in client is its own carrier.
    if [ "$VIA_WEB" -ne 0 ] && [ "$CLIENT" != builtin ] && [ "$IN_CONTAINER" -eq 0 ]; then
        case "$CARRIER_OPT" in
            python) [ -n "$PYTHON" ] || { [ "$VIA_WEB" -eq 1 ] && die "--carrier python: no python3 on this machine"; note "no python3 here (--carrier python): the tunnel uses the SSH port only"; VIA_WEB=0; } ;;
            binary) [ -n "$CARRIER_TARGET" ] || { [ "$VIA_WEB" -eq 1 ] && die "--carrier binary: no prebuilt telepy-carrier for $OS/$ARCH"; note "no prebuilt telepy-carrier for $OS/$ARCH (--carrier binary): the tunnel uses the SSH port only"; VIA_WEB=0; } ;;
            *) if [ -z "$CARRIER_TARGET" ] && [ -z "$PYTHON" ]; then
                   [ "$VIA_WEB" -eq 1 ] && die "the web port needs a carrier: no prebuilt telepy-carrier for $OS/$ARCH and no python3 on this machine (installing python3 would do)"
                   note "no prebuilt telepy-carrier for $OS/$ARCH and no python3 here: the tunnel uses the SSH port only (installing python3 would enable the web-port fallback)"
                   VIA_WEB=0
               fi ;;
        esac
    fi

    CURRENT_USER=$(id -un)
    IS_ROOT=0
    [ "$(id -u)" -eq 0 ] && IS_ROOT=1

    # --- the account Telepy will log in to ---------------------------------------------------------
    if [ -z "$TARGET_USER" ]; then
        if [ "$IS_ROOT" -eq 1 ] && [ -n "${SUDO_USER:-}" ] && [ "${SUDO_USER:-}" != root ]; then
            TARGET_USER=$SUDO_USER
        else
            TARGET_USER=$CURRENT_USER
        fi
    fi
    case "$TARGET_USER" in
        ""|-*|*[!A-Za-z0-9._-]*) die "invalid user name: $TARGET_USER" ;;
    esac
    if [ "$IS_ROOT" -eq 0 ] && [ "$TARGET_USER" != "$CURRENT_USER" ]; then
        die "run with sudo to set up another account ($TARGET_USER)"
    fi
    id "$TARGET_USER" >/dev/null 2>&1 || die "no such user: $TARGET_USER"
    TARGET_HOME=$(eval "printf '%s' ~$TARGET_USER")
    [ -d "$TARGET_HOME" ] || die "the home directory of $TARGET_USER was not found"
    case "$TARGET_HOME" in
        *[!A-Za-z0-9._/-]*) die "unsupported home directory path: $TARGET_HOME" ;;
    esac
    TARGET_GROUP=$(id -gn "$TARGET_USER")
    TARGET_UID=$(id -u "$TARGET_USER")
    SSH_DIR=${SSH_DIR_OPT:-"$TARGET_HOME/.ssh"}
    case "$SSH_DIR" in *[!A-Za-z0-9._/-]*) die "unsupported --ssh-dir path: $SSH_DIR" ;; esac
    # Services start from / (systemd, launchd, procd, cron): a relative folder is taken from where this runs.
    case "$SSH_DIR" in /*) ;; *) SSH_DIR="$(pwd)/$SSH_DIR" ;; esac
    fs=$(fs_type "$SSH_DIR")
    case "$fs" in tmpfs|ramfs) warn "$SSH_DIR is on $fs: everything written there is lost at reboot (pass --ssh-dir)" ;; esac
    note "login account: $TARGET_USER (uid $TARGET_UID, home $TARGET_HOME); installer: $CURRENT_USER$([ "$IS_ROOT" -eq 1 ] && printf ' (root)')"

    # --- service manager -------------------------------------------------------------------------------------
    SERVICE=""
    if [ -n "$SERVICE_OPT" ]; then
        SERVICE=$SERVICE_OPT
        case "$SERVICE" in
            procd) { [ -f /etc/rc.common ] && [ -d /etc/init.d ]; } || die "--service procd: this is not an OpenWrt-style system (/etc/rc.common)"
                   [ "$IS_ROOT" -eq 1 ] || die "--service procd needs root (writes /etc/init.d)" ;;
            systemd) have systemctl || die "--service systemd: no systemctl" ;;
            launchd) have launchctl || die "--service launchd: no launchctl" ;;
            docker|compose) dj_engine ;;
        esac
    elif [ "$OS" = Linux ] && [ "$IS_ROOT" -eq 1 ] && [ -x /sbin/procd ] && [ -f /etc/rc.common ] && [ -d /etc/init.d ] && pidof procd >/dev/null 2>&1; then
        SERVICE=procd
    elif [ "$OS" = Linux ] && [ "$IS_ROOT" -eq 1 ] && have systemctl && [ -d /run/systemd/system ]; then
        SERVICE=systemd
    elif [ "$OS" = Linux ] && [ "$IS_ROOT" -eq 0 ] && have systemctl && systemctl --user show-environment >/dev/null 2>&1; then
        SERVICE=systemd
    elif [ "$OS" = Darwin ] && have launchctl; then
        SERVICE=launchd
    else
        SERVICE=loop
    fi
    case "$SERVICE" in
        procd) SERVICE_DESC="procd (/etc/init.d, logread)" ;;
        systemd) if [ "$IS_ROOT" -eq 1 ]; then SERVICE_DESC="systemd (system unit)"; else SERVICE_DESC="systemd --user (stops at logout unless lingering)"; fi ;;
        launchd) if [ "$IS_ROOT" -eq 1 ]; then SERVICE_DESC="launchd (LaunchDaemon)"; else SERVICE_DESC="launchd (LaunchAgent, while logged in)"; fi ;;
        docker) SERVICE_DESC="a Docker container (restarted by Docker)" ;;
        compose) SERVICE_DESC="a Docker container from a compose file (restarted by Docker)" ;;
        loop) if have crontab; then SERVICE_DESC="background loop + @reboot crontab"; else SERVICE_DESC="background loop only (no crontab: not restarted at boot)"; fi ;;
    esac
    note "service manager: $SERVICE_DESC"

    # --- this machine's SSH server ------------------------------------------------------------------
    SSH_PORT_GIVEN=$SSH_PORT
    if [ -z "$SSH_PORT" ]; then
        # A UCI-configured Dropbear says its port there.
        if have uci; then
            SSH_PORT=$(uci -q get dropbear.@dropbear[0].Port 2>/dev/null | head -n 1 || true)
        fi
        [ -n "$SSH_PORT" ] || SSH_PORT=$( { sshd -T 2>/dev/null || /usr/sbin/sshd -T 2>/dev/null || true; } | awk '$1 == "port" { print $2; exit }')
        [ -n "$SSH_PORT" ] || SSH_PORT=22
    fi
    step "Checking the SSH server on port $SSH_PORT"
    SSH_HOST_OPT=$SSH_HOST
    detect_ssh_server
    # Nothing at all answers on the port (refused, or no listener): offer to start the SSH server that is installed, or
    # to install one, and ask first (offer_fix). A port or address chosen with --ssh-port / --ssh-host is never "fixed"
    # this way, and macOS has its own switch (Remote Login, below).
    if [ -z "$BANNER" ] && [ -z "$SSH_PORT_GIVEN" ] && [ -z "$SSH_HOST_OPT" ] && [ "$OS" != Darwin ] \
        && { [ "$PROBE_NOLISTEN" -eq 1 ] || { [ -r /proc/net/tcp ] && [ -z "$LISTEN_ADDRS" ]; }; }; then
        sshd_fix
        if [ -n "$SSHD_FIX" ]; then
            sf_note="By default it listens on port $SSH_PORT on every network interface, so others on your network can reach it unless a firewall blocks the port. Telepy needs no open port for it: the tunnel brings Telepy's logins to it from 127.0.0.1."
            [ "$IS_ROOT" -eq 1 ] || sf_note="This runs with sudo, which may ask for your password. $sf_note"
            [ -z "$SSHD_NOTE" ] || sf_note="$sf_note $SSHD_NOTE"
            if offer_fix "$SSHD_WHAT" "Telepy logs in to this machine through its own SSH server; it is one more service that listens for logins." "$SSHD_FIX" "$sf_note"; then
                # A server just installed or started may take a moment to listen.
                sf_try=0
                while [ "$sf_try" -lt 10 ]; do
                    detect_ssh_server
                    if [ -n "$BANNER" ] || [ -n "$LISTEN_ADDRS" ]; then break; fi
                    sf_try=$((sf_try + 1))
                    sleep 2
                done
                if [ -n "$BANNER" ] || [ -n "$LISTEN_ADDRS" ]; then note "the SSH server answers on port $SSH_PORT now"; fi
            fi
        fi
    fi
    [ -z "$SERVER_DESC" ] || note "ssh server: $SERVER_DESC on $SSH_HOST:$SSH_PORT"

    # This machine's SSH host keys: Telepy pins them (no trust-on-first-use later) and uses them to tell machines apart,
    # so a machine that already belongs to another account's tunnel is refused instead of taken over.
    # Candidates come from several sources; each one is accepted only after a strict handshake with exactly that key.
    CANDIDATES=""
    if [ "$IS_ROOT" -eq 1 ] && have dropbearkey; then
        for f in /etc/dropbear/dropbear_*_host_key; do
            [ -s "$f" ] || continue
            line=$(dropbearkey -y -f "$f" 2>/dev/null | grep '^ssh-\|^ecdsa-' | head -n 1 || true)
            [ -n "$line" ] && add_candidate "$(printf '%s' "$line" | awk '{print $1}')" "$(printf '%s' "$line" | awk '{print $2}')" "dropbearkey -y $f"
        done
    fi
    for f in /etc/ssh/ssh_host_*_key.pub; do
        [ -r "$f" ] || continue
        add_candidate "$(awk '{print $1}' "$f")" "$(awk '{print $2}' "$f")" "$f"
    done
    : > "$TMP/verified"
    check_candidates
    # (A container's client reads no RSA: there, only a key it can check will do.)
    hk_enough='^0\|'
    [ "$IN_CONTAINER" -eq 0 ] || hk_enough='^0\|[^|]*\|(ssh-ed25519|ecdsa-)'
    ask_host_keys
    # Refused meanwhile: what could not be told is asked again, once.
    if ! grep -qE "$hk_enough" "$TMP/verified" && sshd_wait; then
        grep '^[014]|' "$TMP/verified" > "$TMP/verified.told" || true
        mv -f "$TMP/verified.told" "$TMP/verified"
        check_candidates
        ask_host_keys
    fi
    HOST_KEYS_JSON=""
    HOST_KEY_SOURCE=""
    MISMATCHED=""
    NO_SERVER=0
    while IFS='|' read -r rc src pair; do
        case "$rc" in
            0) HOST_KEYS_JSON="$HOST_KEYS_JSON${HOST_KEYS_JSON:+,}\"$pair\""; [ -n "$HOST_KEY_SOURCE" ] || HOST_KEY_SOURCE=$src
               note "host key ${pair%% *} from $src: verified by a strict handshake" ;;
            1) MISMATCHED="$MISMATCHED $src"; note "host key ${pair%% *} from $src: the server on $SSH_HOST:$SSH_PORT has a DIFFERENT key (ignored)" ;;
            2) NO_SERVER=1 ;;
            4) note "host key ${pair%% *} from $src: not checked (the built-in client checks ed25519 and ecdsa host keys only)" ;;
            *) note "host key ${pair%% *} from $src: could not be verified (the handshake ended in an unexpected way)" ;;
        esac
    done < "$TMP/verified"
    if [ -z "$HOST_KEYS_JSON" ]; then
        say ""
        if [ "$NO_SERVER" -eq 1 ] || [ "$PROBE_REFUSED" -eq 1 ] || { [ -z "$CANDIDATES" ] && [ -r /proc/net/tcp ] && [ -z "$LISTEN_ADDRS" ]; }; then
            if [ "$OS" = Darwin ]; then
                die "no SSH server answers on $SSH_HOST:$SSH_PORT. Turn on Remote Login (System Settings > General > Sharing), or pass --ssh-port."
            fi
            die "no SSH server answers on $SSH_HOST:$SSH_PORT (checked by connecting, not by ssh-keyscan). Start one ($(pkg_hint sshd)), or pass --ssh-port / --ssh-host."
        fi
        if [ -z "$CANDIDATES" ]; then
            die "the SSH server on $SSH_HOST:$SSH_PORT answers, but its host key could not be read: no readable /etc/ssh/ssh_host_*_key.pub, no dropbearkey/-y as root (/etc/dropbear/*_host_key), and no ssh-keyscan. Run as root, or install openssh-client (ssh-keyscan)."
        fi
        die "none of the host keys found (${MISMATCHED:-none}) matched the server on $SSH_HOST:$SSH_PORT. Is another SSH server listening there? Pass --ssh-port / --ssh-host for the right one."
    fi
    say "ok ($SERVER_DESC)"

    # Where this SSH server reads this account's keys: asked of the server when it can answer (OpenSSH's sshd -T);
    # otherwise found during the install by a login (find_auth_keys): a throwaway key goes into each known location
    # in turn ($AUTH_CANDIDATES) and the first one a loopback login works with is the file. The same rule as Telepy's
    # device key lists; the known locations are candidates, never a rule by distribution or model.
    AUTH_TEST=0
    AUTH_CANDIDATES="$SSH_DIR/authorized_keys $SSH_DIR/authorized_keys2 /etc/dropbear/authorized_keys"
    if [ -n "$AUTH_KEYS_OPT" ]; then
        AUTH_KEYS=$AUTH_KEYS_OPT
        AUTH_KEYS_WHY="--authorized-keys"
    else
        AUTH_KEYS="$SSH_DIR/authorized_keys"
        AUTH_KEYS_WHY="$SERVER_KIND did not say where it reads keys: a login with a throwaway key finds the file during the install"
        AUTH_TEST=1
        if [ "$SERVER_KIND" = openssh ]; then
            akf=$( { sshd -T 2>/dev/null || /usr/sbin/sshd -T 2>/dev/null || true; } | awk '$1 == "authorizedkeysfile" { print $2; exit }')
            if [ -n "$akf" ]; then
                akf=$(printf '%s' "$akf" | sed "s|%h|$TARGET_HOME|g; s|%u|$TARGET_USER|g; s|%%|%|g")
                case "$akf" in /*) ;; *) akf="$TARGET_HOME/$akf" ;; esac
                case "$akf" in *[!A-Za-z0-9._/-]*) ;; *) AUTH_KEYS=$akf; AUTH_KEYS_WHY="sshd -T AuthorizedKeysFile"; AUTH_TEST=0 ;; esac
            fi
        fi
    fi
    case "$AUTH_KEYS" in /*) ;; *) die "--authorized-keys must be an absolute path" ;; esac
    case "$AUTH_KEYS" in *[!A-Za-z0-9._/-]*) die "unsupported authorized_keys path: $AUTH_KEYS" ;; esac
    AUTH_DIR=$(dirname "$AUTH_KEYS")
    note "authorized_keys: $AUTH_KEYS ($AUTH_KEYS_WHY)"
    if [ "$IS_ROOT" -eq 0 ]; then
        if [ -e "$AUTH_KEYS" ] && [ ! -w "$AUTH_KEYS" ]; then die "cannot write $AUTH_KEYS as $CURRENT_USER (run with sudo)"; fi
        if [ ! -e "$AUTH_KEYS" ] && [ -d "$AUTH_DIR" ] && [ ! -w "$AUTH_DIR" ]; then die "cannot write in $AUTH_DIR as $CURRENT_USER (run with sudo)"; fi
    fi

    HOST_NAME=$( (hostname 2>/dev/null || uname -n) | tr -cd 'A-Za-z0-9._-')
    OS_INFO=$(uname -sm | tr -cd 'A-Za-z0-9._ -')

    # --- the gateway: reachable, host key pinned, keepalive probe (before any token is used) --------------------------
    step "Checking the Telepy gateway"
    http GET "$TELEPY_URL/api/join/gateway" || { http_hint; die "cannot reach $TELEPY_URL"; }
    [ "$HTTP_STATUS" = 200 ] || die "$(value ERROR || true) (HTTP $HTTP_STATUS)"
    GATEWAY_HOST=$(value GATEWAY_HOST)
    # The server's name for itself in known_hosts (older servers send none: derive it as before).
    GATEWAY_ALIAS=$(value GATEWAY_ALIAS || true)
    GATEWAY_PORT=$(value GATEWAY_PORT)
    GATEWAY_USER=$(value GATEWAY_USER)
    WS_URL=$(value WS_URL)
    # The site's User-Agent for the web port (older servers send none = the carrier's own, an ordinary browser's).
    # It arrives %XX-encoded, so it needs no quoting in a wrapper, a unit or a loop; anything else is ignored.
    CARRIER_UA=$(value CARRIER_UA || true)
    case "$CARRIER_UA" in *[!A-Za-z0-9%._~/:+,=-]*) warn "ignoring an unexpected User-Agent from Telepy"; CARRIER_UA="" ;; esac
    GW_HOST_KEYS=$(values HOST_KEY)
    case "$GATEWAY_PORT" in ""|*[!0-9]*) die "unexpected answer from Telepy (gateway port)" ;; esac
    case "$GATEWAY_HOST$GATEWAY_USER" in ""|*[!A-Za-z0-9._-]*) die "unexpected answer from Telepy (gateway host)" ;; esac
    case "$GATEWAY_ALIAS" in *[!A-Za-z0-9._-]*) die "unexpected answer from Telepy (gateway alias)" ;; esac
    ALIAS=${GATEWAY_ALIAS:-telepy-$GATEWAY_HOST-$GATEWAY_PORT}
    # From here on the client is the one that will run in the container, and every check below is made from there.
    [ "$IN_CONTAINER" -eq 0 ] || dj_prepare
    mkdir -p "$TMP/gw-home/.ssh"
    KNOWN_HOSTS_TMP="$TMP/gateway.known_hosts"
    : > "$KNOWN_HOSTS_TMP"
    STRICT=yes
    if [ -n "$GW_HOST_KEYS" ]; then
        printf '%s\n' "$GW_HOST_KEYS" | while IFS= read -r hk; do
            [ -n "$hk" ] || continue
            printf '%s %s\n' "$ALIAS" "$hk" >> "$KNOWN_HOSTS_TMP"
            printf '%s %s\n' "$GATEWAY_HOST" "$hk" >> "$TMP/gw-home/.ssh/known_hosts"
        done
        note "gateway: $GATEWAY_USER@$GATEWAY_HOST:$GATEWAY_PORT, $(printf '%s\n' "$GW_HOST_KEYS" | grep -c .) host key(s) pinned"
    else
        [ "$CLIENT" = openssh ] || die "Telepy sent no gateway host keys, and $CLIENT_DESC cannot pin on first use non-interactively (the backend creates them when it starts; ask the admin to check GATEWAY_HOST_KEYS_DIR)"
        STRICT=accept-new
        "$SSH_BIN" -G -o StrictHostKeyChecking=accept-new localhost >/dev/null 2>&1 || STRICT=no
        warn "Telepy sent no gateway host keys (the server has none configured): the key is accepted on first use ($STRICT)"
    fi
    KNOWN_HOSTS=$KNOWN_HOSTS_TMP

    # --- SSH over WebSocket carrier (needed by the probe already) --------------------------------------------------
    PROXY_OPT=""
    PROXY_J=""
    # --auto: the carrier tries the SSH port itself (it wants the gateway's SSH banner) and takes the WebSocket only
    # when that fails, on every connection; no carrier at all just means the SSH port only (--via-web: an error).
    # An HTTPS_PROXY in this environment is written into the wrapper: the service has no environment of its own.
    WS_ARGS="$WS_URL"
    [ "$VIA_WEB" -eq 2 ] && WS_ARGS="--tcp $GATEWAY_HOST:$GATEWAY_PORT $WS_URL"
    WS_PROXY=""
    [ -z "${HTTPS_PROXY:-${https_proxy:-}}" ] || WS_PROXY="--proxy ${HTTPS_PROXY:-$https_proxy} "
    # The wrapper exports the site's User-Agent: a carrier older than the setting ignores the variable, never fails on it.
    WS_ENV=""
    [ -z "$CARRIER_UA" ] || WS_ENV="export TELEPY_USER_AGENT=$CARRIER_UA
"
    if [ "$VIA_WEB" -ne 0 ]; then
        case "$WS_URL" in
            # The built-in client is its own carrier (downloaded and checked already).
            ws://*|wss://*) [ "$CLIENT" = builtin ] || fetch_carrier || true ;;
            *) [ "$VIA_WEB" -eq 1 ] && die "Telepy sent no WebSocket address"; note "Telepy sent no WebSocket address: the tunnel uses the SSH port only"; VIA_WEB=0 ;;
        esac
    fi
    if [ "$VIA_WEB" -ne 0 ] && [ -z "$CARRIER" ]; then
        [ "$VIA_WEB" -eq 1 ] && die "cannot get a web-port carrier: $CARRIER_WHY"
        note "cannot get a web-port carrier ($CARRIER_WHY): the tunnel uses the SSH port only"
        VIA_WEB=0
    fi
    builtin_net
    if [ "$CLIENT" = builtin ] && [ "$VIA_WEB" -ne 0 ]; then
        if [ "$VIA_WEB" -eq 2 ]; then
            note "transport: automatic, the SSH port $GATEWAY_HOST:$GATEWAY_PORT first, else the web port ($WS_URL), chosen by the built-in client${WS_PROXY:+; via the proxy $(proxy_shown)}"
        else
            note "transport: WebSocket on the web port ($WS_URL), spoken by the built-in client${WS_PROXY:+; via the proxy $(proxy_shown)}"
        fi
    elif [ "$VIA_WEB" -ne 0 ]; then
        WS_SH="$TMP/telepy-ws.sh"
        printf '#!/bin/sh\n%sexec %s %s%s\n' "$WS_ENV" "$WS_CMD" "$WS_PROXY" "$WS_ARGS" > "$WS_SH"
        chmod 700 "$WS_SH"
        PROXY_OPT="-o ProxyCommand=$WS_SH "
        PROXY_J="-J $WS_SH"
        if [ "$VIA_WEB" -eq 2 ]; then
            note "transport: automatic, the SSH port $GATEWAY_HOST:$GATEWAY_PORT first, else the web port ($WS_URL); carrier: $CARRIER_DESC${WS_PROXY:+; via the proxy $(proxy_shown)}"
        else
            note "transport: WebSocket on the web port ($WS_URL); carrier: $CARRIER_DESC${WS_PROXY:+; via the proxy $(proxy_shown)}"
        fi
    fi

    # Keepalive probe. Both runs are the same connection to the same gateway; only ServerAlive differs. On some
    # 32-bit OpenWrt builds (fortify-headers ppoll time_t bug, openwrt/openwrt #12574, e.g. ath79 GL-AR750S)
    # any ssh timeout misfires at once, so the key exchange "times out" immediately while a run without
    # ServerAlive completes. Then TCP keepalive is used instead (SSH-level heartbeats off, slower dead-link
    # detection; procd / systemd restart ssh only when it exits).
    KEEPALIVE_WHY=""
    COMPAT=""
    KEEPALIVE=""
    case "$CLIENT" in
        openssh)
            SA_OPTS="-o ServerAliveInterval=30 -o ServerAliveCountMax=3"
            if [ "$COMPAT_OPT" = force ]; then
                probe_gateway ""
                case "$GW_PROBE" in
                    ok) COMPAT=no_server_alive; KEEPALIVE=tcp; KEEPALIVE_WHY="--compat-no-server-alive given; the plain handshake works" ;;
                    hostkey) die "the gateway's host key does not match what Telepy announced: $(gw_last)" ;;
                    *) die "cannot complete an SSH handshake with $GATEWAY_HOST:$GATEWAY_PORT ($GW_PROBE): $(gw_last). Outbound TCP to that port must be allowed." ;;
                esac
            else
                probe_gateway "$SA_OPTS"
                r1=$GW_PROBE
                case "$r1" in
                    ok) KEEPALIVE=ssh; KEEPALIVE_WHY="handshake with ServerAliveInterval=30 completed" ;;
                    hostkey) die "the gateway's host key does not match what Telepy announced: $(gw_last)" ;;
                    unreachable) die "cannot connect to $GATEWAY_HOST:$GATEWAY_PORT: $(gw_last). Outbound TCP to that port must be allowed (or use --via-web)." ;;
                    *)
                        first_out=$(gw_last)
                        probe_gateway ""
                        case "$GW_PROBE" in
                            ok)
                                ALT_WHY=""
                                if [ "$r1" = timeout ] && [ -z "$CLIENT_OPT" ] && keepalive_client "$first_out"; then
                                    note "OpenSSH's ServerAliveInterval misfires here ($first_out): $CLIENT_DESC runs the tunnel instead, with its own keepalive"
                                else
                                    [ -z "$ALT_WHY" ] || note "no other client can take over the keepalive: $ALT_WHY"
                                    if [ "$COMPAT_OPT" = never ]; then
                                        die "the handshake times out as soon as ServerAliveInterval is set ($first_out), but works without it: this build's ssh timeouts misfire (OpenWrt #12574). Re-run with --compat-no-server-alive to use TCP keepalive instead."
                                    fi
                                    COMPAT=no_server_alive; KEEPALIVE=tcp
                                    KEEPALIVE_WHY="with ServerAliveInterval=30 the key exchange timed out at once ($first_out); without it the handshake completed"
                                fi ;;
                            hostkey) die "the gateway's host key does not match what Telepy announced: $(gw_last)" ;;
                            *) die "cannot complete an SSH handshake with $GATEWAY_HOST:$GATEWAY_PORT ($r1 / $GW_PROBE): $(gw_last). Outbound TCP to that port must be allowed (or use --via-web)." ;;
                        esac ;;
                esac
            fi
            if [ "$CLIENT" = openssh ] && [ -z "$CLIENT_OPT$COMPAT" ] && from_a_package "$OSSH_BIN"; then
                if package_client; then
                    note "$OSSH_DESC is a package here, which a firmware upgrade takes away: $CLIENT_DESC runs the tunnel instead (--client openssh keeps OpenSSH)"
                else
                    note "$OSSH_DESC is a package here, which a firmware upgrade takes away, but it runs the tunnel: $ALT_WHY"
                fi
            fi ;;
        dbclient)
            probe_gateway ""
            case "$GW_PROBE" in
                ok) KEEPALIVE="ssh (-K 30)"; KEEPALIVE_WHY="handshake completed; dbclient keeps the link alive with -K 30" ;;
                hostkey) die "the gateway's host key does not match what Telepy announced: $(gw_last)" ;;
                closed) die "the gateway closed the connection during the key exchange ($(gw_last)). Telepy's gateway may be too old for this dbclient's key exchange; update Telepy, or install OpenSSH on this device and re-run with --client openssh." ;;
                *) die "cannot complete an SSH handshake with $GATEWAY_HOST:$GATEWAY_PORT ($GW_PROBE): $(gw_last). Outbound TCP to that port must be allowed." ;;
            esac
            [ "$COMPAT_OPT" = force ] && note "--compat-no-server-alive does not apply to dbclient (its -K keepalive is not affected)" ;;
        builtin)
            # One probe is enough: the built-in client keeps its own timers (the ppoll bug of some OpenWrt builds that
            # breaks ssh's ServerAliveInterval does not touch it), so there is no compat mode.
            probe_gateway
            case "$GW_PROBE" in
                ok) KEEPALIVE="ssh (built-in, 30 s)"; KEEPALIVE_WHY="handshake completed over the ${GW_WAY:-ssh} port; the built-in client sends an SSH keepalive after 30 s without traffic" ;;
                hostkey) die "the gateway's host key does not match what Telepy announced: $(gw_last)" ;;
                unreachable) die "cannot connect to Telepy ($BI_NET): $(gw_last). Outbound TCP to $GATEWAY_HOST:$GATEWAY_PORT must be allowed (or use --via-web / --auto)." ;;
                *) die "cannot complete an SSH handshake with Telepy ($GW_PROBE): $(gw_last)" ;;
            esac
            [ "$COMPAT_OPT" != force ] || note "--compat-no-server-alive does not apply to the built-in client (it has its own keepalive)" ;;
    esac
    if [ -n "$COMPAT" ]; then
        warn "compat mode: SSH keepalives are OFF (ServerAliveInterval=0, TCPKeepAlive=yes). Why: $KEEPALIVE_WHY. A dead link is noticed later (TCP keepalive, often 2+ hours unless the kernel is tuned), and the service restarts ssh only when it exits."
    else
        note "keepalive: $KEEPALIVE ($KEEPALIVE_WHY)"
    fi

    if [ "$CHECK_ONLY" -eq 1 ]; then
        say ""
        say "Preflight passed. This machine would join with:"
        say "  shell            $SHELL_KIND"
        say "  http             $HTTP_TOOL"
        say "  ssh client       $CLIENT_DESC ($SSH_BIN)"
        say "  ssh server       ${SERVER_DESC:-unknown} on $SSH_HOST:$SSH_PORT, host key from $HOST_KEY_SOURCE"
        if [ "$AUTH_TEST" -eq 1 ]; then say "  authorized_keys  found by a login during the install, among: $AUTH_CANDIDATES"
        else say "  authorized_keys  $AUTH_KEYS"; fi
        say "  service          $SERVICE_DESC"
        [ "$IN_CONTAINER" -eq 0 ] || say "  container        reaches the SSH server at $DJ_FORWARD ($DJ_NET_DESC)"
        say "  gateway          $GATEWAY_USER@$GATEWAY_HOST:$GATEWAY_PORT (host key pinned: $STRICT)"
        say "  keepalive        ${COMPAT:+TCP only (compat mode) — }$KEEPALIVE_WHY"
        [ "$VIA_WEB" -eq 0 ] || say "  web port         $CARRIER_DESC"
        say "No token was used. Create the join command in Telepy and run it the same way."
        exit 0
    fi

    # --- which authorized_keys the server reads -----------------------------------------------------
    # Without root, a system service already running a tunnel with this key to this server cannot be replaced: say so
    # before anything (authorized_keys, the key, the registration) is touched. Only one join gets past here at a time.
    [ -d "$SSH_DIR" ] || own_ssh_dir
    join_lock
    if [ "$IS_ROOT" -eq 0 ] && SYS_SVC=$(system_service_with_key); then
        die "this machine already runs a Telepy tunnel with this key as a system service ($SYS_SVC), and only root can replace it. Nothing was changed: run the same command again with sudo."
    fi
    if [ "$AUTH_TEST" -eq 1 ]; then
        step "Finding where this SSH server reads $TARGET_USER's keys"
        if find_auth_keys || { sshd_wait && find_auth_keys; }; then
            AUTH_KEYS_WHY="a login with a throwaway key worked through this file"
        else
            AUTH_KEYS_WHY="$AUTH_KEYS_WHY; not confirmed ($AUTH_TEST_WHY), so the usual place is used and Telepy's own login at the end tells whether it works"
        fi
        AUTH_DIR=$(dirname "$AUTH_KEYS")
        note "authorized_keys: $AUTH_KEYS ($AUTH_KEYS_WHY)"
    fi

    # Telepy's own login comes from this machine's address too, and it is tried once: not while that is refused. (After
    # the last connection of this script's own, and before the first thing it creates.)
    case "$SERVER_KIND" in openssh|"") sshd_wait || true ;; esac

    # --- tunnel key ---------------------------------------------------------------------------------
    step "Preparing the tunnel key"
    own_ssh_dir
    KEY_OPENSSH="$SSH_DIR/telepy_tunnel_ed25519"
    KEY_DROPBEAR="$SSH_DIR/telepy_tunnel_dropbear"
    # A key an earlier join made with Dropbear's ssh-keygen (see openssh_keygen): Dropbear's format under the OpenSSH
    # name. It goes where such keys belong, and is converted, replaced or used there below. `ln` never replaces a file
    # that is there (another join may run at the same moment), and nothing is registered unless the move worked.
    if [ -f "$KEY_OPENSSH" ] && have dropbearkey && ! grep -q '^-----BEGIN' "$KEY_OPENSSH" 2>/dev/null \
        && dropbearkey -y -f "$KEY_OPENSSH" 2>/dev/null | grep -q '^ssh-'; then
        KEPT="$KEY_DROPBEAR"
        ln "$KEY_OPENSSH" "$KEPT" 2>/dev/null || { KEPT="$KEY_OPENSSH.dropbear"; ln "$KEY_OPENSSH" "$KEPT" 2>/dev/null; } \
            || die "$KEY_OPENSSH is a Dropbear-format key, which only dbclient reads, and it could not be moved aside. Rename it, then run this again."
        ! grep -q '^-----BEGIN' "$KEY_OPENSSH" 2>/dev/null || die "another join is changing $KEY_OPENSSH right now; run this again when it is done"
        rm -f "$KEY_OPENSSH" "$KEY_OPENSSH.pub"
        note "$KEY_OPENSSH was in Dropbear's format, which only dbclient reads: moved to $KEPT"
        [ "$KEPT" = "$KEY_DROPBEAR" ] || note "$KEY_DROPBEAR is another key and stays; to use the moved one with --client dbclient, swap the two files first"
    fi
    PUB_HAD_O=0; if [ -f "$KEY_OPENSSH.pub" ]; then PUB_HAD_O=1; fi
    PUB_HAD_D=0; if [ -f "$KEY_DROPBEAR.pub" ]; then PUB_HAD_D=1; fi
    KEY_FORMAT=openssh
    KEY_NEW=0
    PUB_NEW=0
    case "$CLIENT" in
        openssh|builtin)
            KEY=$KEY_OPENSSH
            if [ ! -f "$KEY" ] && [ -f "$KEY_DROPBEAR" ]; then
                if have dropbearconvert && dropbearconvert dropbear openssh "$KEY_DROPBEAR" "$KEY" >/dev/null 2>&1; then
                    KEY_NEW=1
                    say "converted the existing Dropbear-format key to OpenSSH format (same device, same tunnel)"
                else
                    warn "an earlier Dropbear-format key exists ($KEY_DROPBEAR) and cannot be converted (no dropbearconvert): a new key is created, which Telepy sees as a new device; delete the earlier tunnel in Telepy if it is not needed$([ -z "$DB_BIN" ] || printf ', or keep it by running this with --client dbclient')"
                fi
            fi
            if [ ! -f "$KEY" ]; then
                if openssh_keygen && [ "$CLIENT" = builtin ] && ssh-keygen -q -t ed25519 -N '' -C "telepy-tunnel@$HOST_NAME" -f "$KEY" </dev/null 2>/dev/null; then
                    # The built-in client reads ed25519 only: never the RSA fallback below.
                    KEY_NEW=1
                    say "created $KEY"
                elif openssh_keygen && [ "$CLIENT" = openssh ]; then
                    ssh-keygen -q -t ed25519 -N '' -C "telepy-tunnel@$HOST_NAME" -f "$KEY" </dev/null 2>/dev/null \
                        || ssh-keygen -q -t rsa -b 3072 -N '' -C "telepy-tunnel@$HOST_NAME" -f "$KEY" </dev/null \
                        || die "could not create $KEY"
                    KEY_NEW=1
                    say "created $KEY"
                else
                    # Only the built-in client gets here (OpenSSH needs ssh-keygen, checked above).
                    "$SSH_BIN" keygen -C "telepy-tunnel@$HOST_NAME" "$KEY" >/dev/null || die "could not create $KEY (telepy-carrier keygen)"
                    KEY_NEW=1
                    say "created $KEY (telepy-carrier keygen)"
                fi
            else
                say "using $KEY"
            fi
            if [ ! -s "$KEY.pub" ]; then
                if openssh_keygen; then ssh-keygen -y -P '' -f "$KEY" </dev/null > "$KEY.pub" || { rm -f "$KEY.pub"; die "cannot read the public key of $KEY (does it have a passphrase?)"; }
                else "$SSH_BIN" keygen -y "$KEY" > "$KEY.pub" || { rm -f "$KEY.pub"; die "cannot read the public key of $KEY"; }; fi
            fi
            PUBLIC_KEY=$(tr -d '"\\\r\n' < "$KEY.pub") ;;
        dbclient)
            KEY=$KEY_DROPBEAR
            KEY_FORMAT=dropbear
            if [ ! -f "$KEY" ] && [ -f "$KEY_OPENSSH" ]; then
                rm -f "$KEY.convert"
                if have dropbearconvert && dropbearconvert openssh dropbear "$KEY_OPENSSH" "$KEY.convert" >/dev/null 2>&1 \
                    && { [ "$KEY_SWITCHED" -eq 0 ] || [ "$(id_pub_dropbear "$KEY.convert")" = "$ID_PUB" ]; } && mv -f "$KEY.convert" "$KEY"; then
                    KEY_NEW=1
                    say "converted the existing OpenSSH-format key to Dropbear format (same device, same tunnel)"
                elif [ "$KEY_SWITCHED" -eq 1 ]; then
                    rm -f "$KEY.convert"
                    die "could not convert $KEY_OPENSSH for dbclient this time (it worked in the check before): nothing was registered; run again, or with --client openssh"
                else
                    rm -f "$KEY.convert"
                    warn "an earlier OpenSSH-format key exists ($KEY_OPENSSH) and dbclient cannot read it (no dropbearconvert): a new key is created, which Telepy sees as a new device"
                fi
            fi
            if [ ! -f "$KEY" ]; then
                dropbearkey -t ed25519 -f "$KEY" >/dev/null 2>&1 || die "could not create $KEY (dropbearkey)"
                KEY_NEW=1
                say "created $KEY (Dropbear format)"
            else
                say "using $KEY"
            fi
            PUBLIC_KEY=$(dropbearkey -y -f "$KEY" 2>/dev/null | grep -E '^(ssh-|ecdsa-)' | head -n 1 | tr -d '"\\\r\n')
            [ -n "$PUBLIC_KEY" ] || die "dropbearkey -y could not read $KEY"
            printf '%s\n' "$PUBLIC_KEY" > "$KEY.pub" ;;
    esac
    # A client that took over from OpenSSH runs with the device's own key, or not at all (nothing is registered yet).
    if [ "$KEY_SWITCHED" -eq 1 ] && [ -n "$ID_PUB" ] && [ "$(printf '%s' "$PUBLIC_KEY" | cut -d' ' -f1,2)" != "$ID_PUB" ]; then
        die "the key $CLIENT_DESC would use ($KEY) is not the key Telepy knows this device by: nothing was registered; run again with --client openssh"
    fi
    chmod 600 "$KEY"
    case "$KEY" in
        "$KEY_OPENSSH") if [ "$PUB_HAD_O" -eq 0 ]; then PUB_NEW=1; fi ;;
        *) if [ "$PUB_HAD_D" -eq 0 ]; then PUB_NEW=1; fi ;;
    esac

    [ "$IN_CONTAINER" -eq 0 ] || dj_check_key

    # --- register -----------------------------------------------------------------------------------
    step "Registering this machine with Telepy"
    COMPAT_JSON=""
    [ -z "$COMPAT" ] || COMPAT_JSON="\"$COMPAT\""
    # How the tunnel will actually connect (--auto without python3 ends up on the SSH port only).
    TRANSPORT_NAME=ssh
    [ "$VIA_WEB" -eq 1 ] && TRANSPORT_NAME=websocket
    [ "$VIA_WEB" -eq 2 ] && TRANSPORT_NAME=auto
    [ "$VIA_WEB" -ne 0 ] || CARRIER_FACT=none
    FACTS=$(printf '{"shell":"%s","os":"%s","arch":"%s","http":"%s","client":"%s","server":"%s","init":"%s","keepalive":"%s","key_format":"%s","authorized_keys":"%s","ssh_host":"%s","transport":"%s","carrier":"%s","compat":[%s]}' \
        "$(jstr "$SHELL_KIND")" "$(jstr "$DISTRO")" "$(jstr "$ARCH")" "$(jstr "$HTTP_TOOL")" "$(jstr "$CLIENT_DESC")" "$(jstr "${SERVER_DESC:-unknown}")" \
        "$(jstr "$SERVICE")" "$(jstr "$KEEPALIVE")" "$KEY_FORMAT" "$(jstr "$AUTH_KEYS")" "$(jstr "$SSH_HOST:$SSH_PORT")" "$TRANSPORT_NAME" "$(jstr "$CARRIER_FACT")" "$COMPAT_JSON")
    # The token goes in the body, never in a URL: no proxy, access log or debug log keeps it (it was checked to be
    # [A-Za-z0-9_-] above, so it needs no quoting in JSON).
    BODY=$(printf '{"token":"%s","login_tags":true,"public_key":"%s","hostname":"%s","username":"%s","ssh_port":%s,"os":"%s","name":"%s","host_keys":[%s],"facts":%s}' \
        "$TOKEN" "$PUBLIC_KEY" "$HOST_NAME" "$TARGET_USER" "$SSH_PORT" "$OS_INFO" "$NAME" "$HOST_KEYS_JSON" "$FACTS")
    # Closing the terminal ended the run up to here. From the registration on it does not (until join_signals): Telepy finishes
    # that whether or not the answer is still read, and then this device's services are replaced, which must not stop half
    # way. The terminal may even go because of it, when this runs through the old tunnel (Telepy's web terminal).
    trap '' HUP
    if ! http POST "$TELEPY_URL/api/join/register" "$BODY"; then
        # The request may have arrived and only the answer got lost: never register twice, ask what happened instead.
        http_hint
        say "the registration answer did not arrive; asking Telepy whether it got through"
        http POST "$TELEPY_URL/api/join/status" "$TOKEN_BODY" || die "cannot reach $TELEPY_URL after the registration; run the same command again (the token is still valid if nothing was registered)"
        case "$(value PHASE)" in
            registered|connected|verified)
                http POST "$TELEPY_URL/api/join/config" "$TOKEN_BODY" || die "the registration went through, but the configuration could not be fetched; run the same command again"
                [ "$HTTP_STATUS" = 200 ] || die "$(value ERROR || true) (HTTP $HTTP_STATUS)"
                say "recovered the registration (it had gone through)" ;;
            *) die "the registration did not go through (${HTTP_BODY:-no answer}); run the same command again" ;;
        esac
    else
        case "$HTTP_STATUS" in
            2*) ;;
            4*)
                REFUSED="$(value ERROR || true) (HTTP $HTTP_STATUS)"
                # Only when Telepy says outright that nothing was registered (never on "already used": a retried
                # request may meet the ticket its first attempt did register with).
                if [ "$(value REGISTERED || true)" = 0 ]; then drop_new_key; fi
                die "$REFUSED" ;;
            *) die "$(value ERROR || true) (HTTP $HTTP_STATUS)" ;;
        esac
    fi
    TUNNEL_ID=$(value TUNNEL_ID)
    TUNNEL_NAME=$(value TUNNEL_NAME)
    INSTALL_ID=$(value INSTALL_ID || true)
    REVERSE_PORT=$(value REVERSE_PORT)
    SERVICE_KEY=$(value SERVICE_KEY)
    WEB_URL=$(value WEB_URL)
    [ "$(value GATEWAY_HOST)" = "$GATEWAY_HOST" ] || die "unexpected answer from Telepy (the gateway host changed)"
    [ "$(value GATEWAY_PORT)" = "$GATEWAY_PORT" ] || die "unexpected answer from Telepy (the gateway port changed)"
    case "$TUNNEL_ID$REVERSE_PORT" in ""|*[!0-9]*) die "unexpected answer from Telepy" ;; esac
    case "$TUNNEL_NAME" in ""|*[!A-Za-z0-9._-]*) die "unexpected answer from Telepy" ;; esac
    case "$SERVICE_KEY" in ssh-*|ecdsa-*) ;; *) die "Telepy sent no service key" ;; esac
    case "$INSTALL_ID" in
        "") INSTALL_ID="tunnel-$TUNNEL_ID" ;;
        *[!a-z0-9]*) die "unexpected answer from Telepy" ;;
    esac
    # An existing tunnel: the new service logs in with this join's tag, which is how Telepy tells it from the old one.
    LOGIN_TAG=$(value LOGIN_TAG || true)
    case "$LOGIN_TAG" in *[!a-z0-9]*) die "unexpected answer from Telepy (login tag)" ;; esac
    say "registered as $TUNNEL_NAME (tunnel #$TUNNEL_ID, install id $INSTALL_ID)"
    SAME_MACHINE_AS=$(value SAME_MACHINE_AS || true)
    if [ -n "$SAME_MACHINE_AS" ]; then
        warn "this machine is already your tunnel '$SAME_MACHINE_AS' (same SSH host key). Two tunnels on one machine work, but they manage the same accounts and keys separately; consider adding this account to '$SAME_MACHINE_AS' instead."
    fi

    UNIT="telepy-$INSTALL_ID"
    RECORD="$SSH_DIR/telepy-$INSTALL_ID.install"
    LAUNCHER="$SSH_DIR/telepy-$INSTALL_ID.sh"
    KNOWN_HOSTS="$SSH_DIR/telepy-$INSTALL_ID.known_hosts"
    # From here files of the install are replaced: where what ran before could not be found again from the new ones (a
    # container, now or after this; a loop from before the settings file), the set is copied first.
    dj_open
    cp "$KNOWN_HOSTS_TMP" "$KNOWN_HOSTS"
    chmod 600 "$KNOWN_HOSTS"

    # --- authorize Telepy ---------------------------------------------------------------------------
    step "Authorizing Telepy to log in as $TARGET_USER"
    mkdir -p "$AUTH_DIR"
    [ "$AUTH_DIR" = "$SSH_DIR" ] && chmod 700 "$AUTH_DIR"
    touch "$AUTH_KEYS"
    chmod 600 "$AUTH_KEYS"
    if grep -qxF "$SERVICE_KEY" "$AUTH_KEYS"; then
        say "the service key is already in $AUTH_KEYS"
    else
        if [ -s "$AUTH_KEYS" ] && [ -n "$(tail -c 1 "$AUTH_KEYS")" ]; then printf '\n' >> "$AUTH_KEYS"; fi
        printf '%s\n' "$SERVICE_KEY" >> "$AUTH_KEYS"
        say "added the service key to $AUTH_KEYS"
    fi

    # --- gateway host keys for the tunnel's own client -----------------------------------------------
    DB_KH=""
    DB_KH_LINES=""
    if [ "$CLIENT" = dbclient ]; then
        # dbclient reads only ~/.ssh/known_hosts of the account that runs it, matched by host name (no port, no alias).
        DB_KH="$TARGET_HOME/.ssh/known_hosts"
        mkdir -p "$TARGET_HOME/.ssh"; chmod 700 "$TARGET_HOME/.ssh"
        touch "$DB_KH"
        if [ -s "$DB_KH" ] && [ -n "$(tail -c 1 "$DB_KH")" ]; then printf '\n' >> "$DB_KH"; fi
        printf '%s\n' "$GW_HOST_KEYS" | while IFS= read -r hk; do
            [ -n "$hk" ] || continue
            ty=${hk%% *}
            have_line=$(kh_line_for "$DB_KH" "$GATEWAY_HOST" "$ty")
            if [ -z "$have_line" ]; then
                printf '%s %s\n' "$GATEWAY_HOST" "$hk" >> "$DB_KH"
                printf '%s %s\n' "$GATEWAY_HOST" "$hk" >> "$TMP/db_kh_added"
            elif [ "$have_line" != "$GATEWAY_HOST $hk" ]; then
                printf '%s\n' "$ty" >> "$TMP/db_kh_conflict"
            fi
        done
        if [ -f "$TMP/db_kh_conflict" ]; then
            die "$DB_KH already has a different $(head -n 1 "$TMP/db_kh_conflict") key for $GATEWAY_HOST (dbclient matches host names only, not ports). Remove that line if it is stale, or install OpenSSH and re-run with --client openssh."
        fi
        # Lines an earlier run of this install added (listed in its record) stay ours, so the uninstall still removes them.
        if [ -f "$RECORD" ]; then
            sed -n 's/^KNOWN_HOSTS_LINE=//p' "$RECORD" | while IFS= read -r l; do
                if [ -n "$l" ] && grep -qxF -- "$l" "$DB_KH" 2>/dev/null; then printf '%s\n' "$l" >> "$TMP/db_kh_added"; fi
            done
        fi
        [ -f "$TMP/db_kh_added" ] && DB_KH_LINES=$(sort -u "$TMP/db_kh_added")
        say "pinned the gateway's host key in $DB_KH (for dbclient)"
    fi

    if [ "$IS_ROOT" -eq 1 ]; then
        chown "$TARGET_USER:$TARGET_GROUP" "$SSH_DIR" "$KEY" "$KEY.pub" "$KNOWN_HOSTS" 2>/dev/null || true
        case "$AUTH_KEYS" in "$TARGET_HOME"/*) chown "$TARGET_USER:$TARGET_GROUP" "$AUTH_KEYS" 2>/dev/null || true ;; esac
        [ -z "$DB_KH" ] || chown "$TARGET_USER:$TARGET_GROUP" "$DB_KH" "$TARGET_HOME/.ssh" 2>/dev/null || true
    fi

    # --- the carrier (or the built-in client) next to the key ---------------------------------------------------
    WS_FILES=""; CARRIER_PROGRAM=""; CARRIER_FIRST=""
    if [ "$CLIENT" = builtin ]; then
        # The built-in client runs from next to the key, named after the install id like everything else.
        BI_FINAL="$SSH_DIR/telepy-$INSTALL_ID-ws.bin"
        cp "$SSH_BIN" "$BI_FINAL.telepy-new" && chmod 700 "$BI_FINAL.telepy-new" && mv -f "$BI_FINAL.telepy-new" "$BI_FINAL" || die "cannot write $BI_FINAL"
        [ "$IS_ROOT" -eq 1 ] && chown "$TARGET_USER:$TARGET_GROUP" "$BI_FINAL"
        SSH_BIN=$BI_FINAL; WS_FILES=$BI_FINAL
        say "the built-in client runs from $BI_FINAL"
    elif [ "$VIA_WEB" -ne 0 ]; then
        case "$CARRIER" in
            binary)
                WS_BIN_FINAL="$SSH_DIR/telepy-$INSTALL_ID-ws.bin"
                cp "$WS_BIN" "$WS_BIN_FINAL.telepy-new" && chmod 700 "$WS_BIN_FINAL.telepy-new" && mv -f "$WS_BIN_FINAL.telepy-new" "$WS_BIN_FINAL" || die "cannot write $WS_BIN_FINAL"
                CARRIER_PROGRAM=$WS_BIN_FINAL; WS_FILES=$WS_BIN_FINAL ;;
            *)
                WS_PY_FINAL="$SSH_DIR/telepy-$INSTALL_ID-ws.py"
                cp "$WS_PY" "$WS_PY_FINAL.telepy-new" && chmod 700 "$WS_PY_FINAL.telepy-new" && mv -f "$WS_PY_FINAL.telepy-new" "$WS_PY_FINAL" || die "cannot write $WS_PY_FINAL"
                CARRIER_PROGRAM=$PYTHON; CARRIER_FIRST=$WS_PY_FINAL; WS_FILES=$WS_PY_FINAL ;;
        esac
        [ "$IS_ROOT" -eq 1 ] && chown "$TARGET_USER:$TARGET_GROUP" "$WS_FILES"
        say "the tunnel will connect through $WS_URL (carrier: $CARRIER_DESC)"
    fi

    # --- the settings, the launcher and the service -------------------------------------------------
    # Every value of this install goes into one file ($RECORD); the launcher next to it reads it and the service only
    # starts the launcher. The shared installer above writes all three, the same way a reinstall from Telepy does.
    LOGS=""; NO_LOGS=""
    RUNNING=unknown; BOOT=unknown; SERVICE_KIND=""; SERVICE_NAME=""; SERVICE_FILE=""
    step "Starting the tunnel ($SERVICE_DESC)"
    TI_RETIRE_OTHERS=1; TI_ID=$INSTALL_ID; TI_DIR=$SSH_DIR; TI_USER=$TARGET_USER; TI_HOME=$TARGET_HOME; TI_SUDO=""; TI_SYSTEM=$IS_ROOT
    case "$SERVICE" in
        systemd) if [ "$IS_ROOT" -eq 1 ]; then TI_SERVICE=systemd; else TI_SERVICE=systemd-user; fi ;;
        procd|launchd|docker|compose) TI_SERVICE=$SERVICE ;;
        *) TI_SERVICE=loop ;;
    esac
    # Whether the service can be started as this account at all is asked before anything older is touched.
    if [ "$TI_SERVICE" = loop ]; then ti_loop_as || die "$TI_ERROR"; fi
    # What carried the tunnel until now is only noted here; it goes once the new service is in place (join_commit).
    join_before_start
    case "$VIA_WEB" in 1) WAY=websocket ;; 2) WAY=auto ;; *) WAY=ssh ;; esac
    # Values in any order: ti_install lays the file out (ti_arrange), the same way for every writer.
    ti_begin || die "$TI_ERROR"
    ti_set TUNNEL_ID "$TUNNEL_ID"
    ti_set SERVER "$TELEPY_URL"
    ti_set CLIENT "$CLIENT"
    ti_set CLIENT_BIN "$SSH_BIN"
    ti_set GATEWAY_USER "$GATEWAY_USER"
    [ -z "$LOGIN_TAG" ] || ti_set LOGIN_TAG "$LOGIN_TAG"
    ti_set GATEWAY_HOST "$GATEWAY_HOST"
    ti_set GATEWAY_PORT "$GATEWAY_PORT"
    ti_set HOST_KEY_ALIAS "$ALIAS"
    ti_set HOST_KEY_CHECK "$STRICT"
    ti_set KNOWN_HOSTS "$KNOWN_HOSTS"
    ti_set WAY "$WAY"
    if [ "$WAY" != ssh ]; then
        ti_set WS_URL "$WS_URL"
        ti_set CARRIER "$CARRIER_PROGRAM"
        ti_add CARRIER_ARG "$CARRIER_FIRST"
        ti_set USER_AGENT "$CARRIER_UA"
    fi
    # In a container this machine's SSH server may have another address (SSH_ENDPOINT below stays the one seen from here).
    if [ "$IN_CONTAINER" -eq 1 ]; then ti_set FORWARD "$DJ_FORWARD"; ti_set DOCKER_HOST "$DJ_ENDPOINT"; else ti_set FORWARD "$SSH_HOST:$SSH_PORT"; ti_carry "$RECORD" DOCKER_HOST; fi
    ti_set KEY "$KEY"
    ti_set KEEPALIVE 30
    if [ "$CLIENT" = openssh ]; then
        # The compat mode found by the probe above: no SSH keepalives (they stall this machine's key exchange), TCP's instead.
        if [ -n "$COMPAT" ]; then ti_set KEEPALIVE 0; ti_set TCP_KEEPALIVE yes; else ti_set KEEPALIVE_COUNT 3; fi
    fi
    [ "$WAY" = ssh ] || ti_set HTTP_PROXY "${HTTPS_PROXY:-${https_proxy:-}}"
    # Lines added by hand to this install's earlier settings stay, as far as they still apply: extra arguments and a
    # jump host belong to the client they were written for, and a proxy only matters for the web port (one found in
    # this run's environment wins).
    if grep -q '^FORMAT=' "$RECORD" 2>/dev/null; then
        # A proxy is an address as the tunnel's client sees it: one of a container (host.docker.internal) means nothing to a
        # service of this machine, and 127.0.0.1 is the container itself. The way to Telepy was just checked without it.
        case "$IN_CONTAINER:$(sed -n 's/^SERVICE=//p' "$RECORD" | tail -n 1)" in
            1:docker|1:compose) [ "$WAY" = ssh ] || ti_carry "$RECORD" HTTP_PROXY ;;
            1:*|0:docker|0:compose) if grep -q '^HTTP_PROXY=..*' "$RECORD" && [ -z "${HTTPS_PROXY:-${https_proxy:-}}" ]; then warn "the earlier settings of this install name a proxy, which is not kept: it may be out of reach from where the tunnel runs now, and Telepy was reached without it. To use one, run the command again with HTTPS_PROXY set."; fi ;;
            *) [ "$WAY" = ssh ] || ti_carry "$RECORD" HTTP_PROXY ;;
        esac
        if [ "$(sed -n 's/^CLIENT=//p' "$RECORD" | tail -n 1)" = "$CLIENT" ]; then
            ti_carry "$RECORD" ARG PROXY_COMMAND PROXY_JUMP
            CARRIED=$(grep -E '^(ARG|PROXY_COMMAND|PROXY_JUMP)=' "$RECORD" 2>/dev/null | cut -c1-200 | tr '\n' ' ')
            [ -z "$CARRIED" ] || say "kept from the earlier settings of this install: $CARRIED"
        fi
    fi
    ti_set INSTALLED_AT "$(date -u +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date)"
    ti_set INSTALLER "$CURRENT_USER"
    ti_set SYSTEM "$DISTRO ($OS $ARCH)"
    ti_set SHELL "$SHELL_KIND"
    ti_set SSH_SERVER "${SERVER_DESC:-unknown}"
    ti_set SSH_ENDPOINT "$SSH_HOST:$SSH_PORT"
    ti_set HOST_KEY_SOURCE "$HOST_KEY_SOURCE"
    ti_set AUTHORIZED_KEYS "$AUTH_KEYS"
    # The line as it stands in that file: what the launcher's uninstall offers to take out again.
    ti_set AUTHORIZED_KEYS_LINE "$SERVICE_KEY"
    ti_set KEY_FORMAT "$KEY_FORMAT"
    ti_set COMPAT "$COMPAT"
    if [ -n "$DB_KH" ]; then
        ti_set DBCLIENT_KNOWN_HOSTS "$DB_KH"
        printf '%s\n' "$DB_KH_LINES" > "$TMP/db_kh_lines"
        while IFS= read -r l; do ti_add KNOWN_HOSTS_LINE "$l"; done < "$TMP/db_kh_lines"
    elif [ -f "$RECORD" ] && grep -q '^KNOWN_HOSTS_LINE=' "$RECORD" 2>/dev/null; then
        # This install ran dbclient before and no longer does: the lines it added stay listed (those still there), so
        # the uninstall still removes exactly them.
        old_kh=$(sed -n 's/^DBCLIENT_KNOWN_HOSTS=//p' "$RECORD" | head -n 1)
        if [ -n "$old_kh" ] && [ -f "$old_kh" ]; then
            sed -n 's/^KNOWN_HOSTS_LINE=//p' "$RECORD" > "$TMP/db_kh_old"
            : > "$TMP/db_kh_kept"
            while IFS= read -r l; do
                if [ -n "$l" ] && grep -qxF -- "$l" "$old_kh" 2>/dev/null; then printf '%s\n' "$l" >> "$TMP/db_kh_kept"; fi
            done < "$TMP/db_kh_old"
            if [ -s "$TMP/db_kh_kept" ]; then
                ti_set DBCLIENT_KNOWN_HOSTS "$old_kh"
                while IFS= read -r l; do ti_add KNOWN_HOSTS_LINE "$l"; done < "$TMP/db_kh_kept"
            fi
        fi
    fi
    join_start
    join_signals
    join_unlock
    [ -z "$TI_REPLACED" ] || say "this install ran as another service before ($TI_REPLACED): it was stopped and removed"
    [ -z "$TI_LEFT" ] || warn "an earlier service of this install is still on this device and this account may not remove it: $TI_LEFT. It would compete with the new one for the tunnel; run this again with sudo."
    RUNNING=$TI_RUNNING; BOOT=$TI_BOOT; SERVICE_KIND=$TI_SERVICE; SERVICE_NAME=$TI_NAME; SERVICE_FILE=$TI_FILE
    FILES="$KEY $KEY.pub $KNOWN_HOSTS $RECORD $LAUNCHER${WS_FILES:+ $WS_FILES}"
    case "$TI_SERVICE" in
        procd)
            FILES="$FILES $TI_FILE"
            LOGS="logread -e $UNIT   # or: logread | grep $(basename "$SSH_BIN")"
            say "installed the procd service $UNIT ($TI_FILE)"
            case "$TI_KEPT" in
                yes)
                    FILES="$FILES $(ti_keep_file)"
                    say "a firmware upgrade that keeps the settings (sysupgrade) keeps this tunnel too"
                    if [ "$CLIENT" != builtin ] && from_a_package "$SSH_BIN"; then note "after an upgrade install the package of $SSH_BIN again: the firmware does not have it"; fi ;;
                no) warn "could not write $(ti_keep_file): a firmware upgrade will not keep this tunnel, join again after one" ;;
            esac ;;
        systemd)
            FILES="$FILES $TI_FILE"
            LOGS="journalctl -u $UNIT -f"
            say "installed the systemd service $UNIT" ;;
        systemd-user)
            FILES="$FILES $TI_FILE"
            LOGS="journalctl --user -u $UNIT -f"
            say "installed the user service $UNIT"
            if ! loginctl show-user "$CURRENT_USER" -p Linger 2>/dev/null | grep -q '=yes' && ! loginctl enable-linger "$CURRENT_USER" >/dev/null 2>&1; then
                warn "the tunnel stops when $CURRENT_USER logs out. To keep it running, run: sudo loginctl enable-linger $CURRENT_USER (or re-run this script with sudo)"
                BOOT=login
            fi ;;
        launchd)
            FILES="$FILES $TI_FILE"
            NO_LOGS="none kept on this device. The job's state and last exit code: launchctl print ${TI_DOMAIN:-system}/$TI_NAME"
            say "installed the launchd job $TI_NAME"
            [ "$IS_ROOT" -eq 0 ] && { warn "as a LaunchAgent the tunnel runs while $CURRENT_USER is logged in; re-run with sudo to keep it running all the time"; BOOT=login; } ;;
        docker|compose)
            [ -z "$TI_FILE" ] || FILES="$FILES $TI_FILE"
            LOGS="$(dj_sudo)docker logs -f $UNIT"
            case "$OS:$DJ_OWNER" in Darwin:*|*:0:0) [ "$IS_ROOT" -eq 1 ] || BOOT=docker ;; esac
            say "started the container $UNIT$([ "$TI_SERVICE" = docker ] || printf ' (compose file: %s)' "$TI_FILE")" ;;
        loop)
            NO_LOGS="none kept on this device. To see what the tunnel's command prints: sh $LAUNCHER try"
            if [ "$BOOT" = yes ]; then say "started in the background as $TI_AS; a crontab @reboot entry starts it after a reboot"
            else warn "started in the background as $TI_AS, but it will NOT come back after a reboot (no service manager, or crontab failed)"; fi ;;
    esac
    # The launcher is run by the account it belongs to; it asks for sudo itself where a system file has to go.
    if [ "$IS_ROOT" -eq 1 ] && [ "$TI_AS" != root ]; then UNINSTALL_HOW="as $TI_AS: sh $LAUNCHER uninstall"; else UNINSTALL_HOW="sh $LAUNCHER uninstall"; fi

    # --- self-test ----------------------------------------------------------------------------------
    # Counted in loop turns (2 s each), not in wall-clock time: a router that sets its clock from NTP meanwhile
    # must not make this wait forever or give up at once.
    step "Waiting for Telepy to log in through the tunnel"
    PHASE=""
    DETAIL=""
    CONNECTED=no
    i=0
    bad=0
    while [ "$i" -lt 60 ]; do
        if http POST "$TELEPY_URL/api/join/status" "$TOKEN_BODY" && [ "$HTTP_STATUS" = 200 ]; then
            PHASE=$(value PHASE)
            DETAIL=$(value DETAIL)
            case "$PHASE" in
                waiting|registered) ;;
                connected) [ "$CONNECTED" = yes ] || say "tunnel connected (reverse port $REVERSE_PORT); Telepy is checking the login"; CONNECTED=yes ;;
                verified) CONNECTED=yes; break ;;
                failed) CONNECTED=yes; break ;;
                *) bad=$((bad + 1)) ;;
            esac
        else
            bad=$((bad + 1))
            [ "$bad" -ne 5 ] || warn "Telepy's answers are not what this script expects ($(printf '%s' "${HTTP_ERR:-$HTTP_BODY}" | head -c 100)); still waiting"
        fi
        sleep 2
        i=$((i + 1))
        [ $((i % 10)) -ne 0 ] || say "  still waiting ($((i * 2)) s, phase: ${PHASE:-?})"
    done

    say ""
    say "Files: $FILES"
    say "Settings: $RECORD"
    say "Remove this tunnel from this device: $UNINSTALL_HOW"
    [ -n "$LOGS" ] && say "Logs: $LOGS"
    [ -n "$NO_LOGS" ] && say "Logs: $NO_LOGS"
    say ""
    say "State:"
    say "  files installed        yes"
    case "$BOOT" in
        yes) say "  starts at boot         yes ($SERVICE_KIND: $SERVICE_NAME)" ;;
        docker) say "  starts at boot         when Docker starts ($SERVICE_KIND: $SERVICE_NAME)" ;;
        login) say "  starts at boot         while $CURRENT_USER is logged in only ($SERVICE_KIND)" ;;
        no) say "  starts at boot         NO ($SERVICE_DESC)" ;;
        *) say "  starts at boot         unknown" ;;
    esac
    case "$RUNNING" in
        yes) say "  process running        yes" ;;
        no) say "  process running        NO (see the logs)" ;;
        *) say "  process running        unknown" ;;
    esac
    case "$PHASE" in
        connected|verified|failed) say "  tunnel connected       yes" ;;
        *) say "  tunnel connected       NO (nothing reached the gateway yet)" ;;
    esac
    case "$PHASE" in
        verified) say "  login verified         yes (Telepy logged in as $TARGET_USER)" ;;
        failed) say "  login verified         NO: $DETAIL" ;;
        *) say "  login verified         not yet" ;;
    esac
    [ -z "$COMPAT" ] || say "  keepalive              TCP only (compat mode: $COMPAT)"
    case "$PHASE" in
        verified)
            say ""
            say "Done. $TUNNEL_NAME is online and Telepy can log in as $TARGET_USER."
            say "Open it in Telepy: $WEB_URL"
            ;;
        failed)
            say ""
            die "$DETAIL"
            ;;
        connected)
            say ""
            die "the tunnel is up, but Telepy has not finished checking the login (${DETAIL:-still checking}). Check the device in Telepy: $WEB_URL"
            ;;
        *)
            say ""
            if [ -n "$NO_LOGS" ] && [ "$CLIENT" != builtin ]; then
                say "The service keeps no log on this device, so its command is run once here, without the forward (20 s at most):"
                try_once | sed 's/^/  /'
                say ""
            fi
            die "the tunnel did not come up within 120 seconds. ${LOGS:+Check the logs ($LOGS); }outbound TCP to $GATEWAY_HOST:$GATEWAY_PORT must be allowed. The service keeps retrying every 10 s, and Telepy will show the device once it connects."
            ;;
    esac
}

main "$@"
