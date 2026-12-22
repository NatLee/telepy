#!/bin/sh
# Telepy tunnel launcher (format 1). The same file on every machine: everything that differs is in the .install
# file next to it (same name, KEY=VALUE lines), which is read, never executed.
#
#   sh telepy-<id>.sh             run the tunnel (what the service starts)
#   sh telepy-<id>.sh show        print the command it would run, and stop
#   sh telepy-<id>.sh try         run that command once in the foreground without its forward, to see why it fails
#   sh telepy-<id>.sh carrier     the way to Telepy for the SSH client's ProxyCommand (not for people)
#   sh telepy-<id>.sh uninstall   stop the tunnel's service and remove this install's files
#
# To change something by hand: edit the .install file, then restart the service. Telepy rewrites the lines above
# "this machine's" on its next reinstall and keeps the ones below.
FORMAT_KNOWN=1

SELF=$0
case "$SELF" in /*) ;; *) SELF=$(pwd)/$SELF ;; esac
CONF=${SELF%.sh}.install
DIR=$(dirname "$SELF")

fail() { printf 'telepy: %s\n' "$1" >&2; exit "${2:-78}"; }

[ -f "$CONF" ] || fail "no settings file: $CONF"
[ -r "$CONF" ] || fail "cannot read $CONF"

# Whoever runs this owns it: root never runs a launcher or settings another account can change.
if [ "$(id -u 2>/dev/null)" = 0 ]; then
    for f in "$SELF" "$CONF" "$DIR"; do
        owner=$(ls -ldn "$f" 2>/dev/null | awk '{print $3}')
        [ "$owner" = 0 ] || fail "$f does not belong to root, so root will not run it. Run it as its owner instead."
    done
fi

# --- the settings: one pass over the file, values as they are written (no quoting, nothing expanded) --------
FORMAT="" INSTALL_ID="" CLIENT="" CLIENT_BIN="" GATEWAY_USER="" LOGIN_TAG="" GATEWAY_HOST="" GATEWAY_PORT=""
HOST_KEY_ALIAS="" HOST_KEY_CHECK="" KNOWN_HOSTS="" WAY="" WS_URL="" CARRIER="" USER_AGENT="" KEY="" FORWARD=""
SERVICE="" SERVICE_NAME="" SERVICE_FILE="" KEEPALIVE="" KEEPALIVE_COUNT="" TCP_KEEPALIVE="" PROXY_COMMAND="" PROXY_JUMP=""
HTTP_PROXY_URL="" DBCLIENT_KNOWN_HOSTS="" DOCKER_AT=""
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in ""|"#"*) continue ;; esac
    key=${line%%=*}
    val=${line#*=}
    case "$key" in
        FORMAT) FORMAT=$val ;;
        INSTALL_ID) INSTALL_ID=$val ;;
        CLIENT) CLIENT=$val ;;
        CLIENT_BIN) CLIENT_BIN=$val ;;
        GATEWAY_USER) GATEWAY_USER=$val ;;
        LOGIN_TAG) LOGIN_TAG=$val ;;
        GATEWAY_HOST) GATEWAY_HOST=$val ;;
        GATEWAY_PORT) GATEWAY_PORT=$val ;;
        HOST_KEY_ALIAS) HOST_KEY_ALIAS=$val ;;
        HOST_KEY_CHECK) HOST_KEY_CHECK=$val ;;
        KNOWN_HOSTS) KNOWN_HOSTS=$val ;;
        WAY) WAY=$val ;;
        WS_URL) WS_URL=$val ;;
        CARRIER) CARRIER=$val ;;
        USER_AGENT) USER_AGENT=$val ;;
        KEY) KEY=$val ;;
        FORWARD) FORWARD=$val ;;
        SERVICE) SERVICE=$val ;;
        SERVICE_NAME) SERVICE_NAME=$val ;;
        SERVICE_FILE) SERVICE_FILE=$val ;;
        DOCKER_HOST) DOCKER_AT=$val ;;
        KEEPALIVE) KEEPALIVE=$val ;;
        KEEPALIVE_COUNT) KEEPALIVE_COUNT=$val ;;
        TCP_KEEPALIVE) TCP_KEEPALIVE=$val ;;
        PROXY_COMMAND) PROXY_COMMAND=$val ;;
        PROXY_JUMP) PROXY_JUMP=$val ;;
        HTTP_PROXY) HTTP_PROXY_URL=$val ;;
        DBCLIENT_KNOWN_HOSTS) DBCLIENT_KNOWN_HOSTS=$val ;;
    esac
done < "$CONF"

case "$FORMAT" in
    "") fail "$CONF has no FORMAT line" ;;
    *[!0-9]*) fail "$CONF: FORMAT is not a number" ;;
esac
[ "$FORMAT" -le "$FORMAT_KNOWN" ] || fail "$CONF is format $FORMAT; this launcher knows format $FORMAT_KNOWN. Reinstall the tunnel from Telepy."
need() { eval "nv=\$$1"; [ -n "$nv" ] || fail "$CONF has no $1 line"; }
need INSTALL_ID; need CLIENT; need CLIENT_BIN; need GATEWAY_USER; need GATEWAY_HOST; need FORWARD
case "$INSTALL_ID" in *[!a-z0-9]*) fail "$CONF: INSTALL_ID is not an install id" ;; esac
[ "telepy-$INSTALL_ID.sh" = "$(basename "$SELF")" ] || fail "$CONF belongs to install $INSTALL_ID, not to $(basename "$SELF")"
: "${GATEWAY_PORT:=22}"
: "${WAY:=ssh}"
: "${HOST_KEY_CHECK:=yes}"
: "${KNOWN_HOSTS:=$DIR/telepy-$INSTALL_ID.known_hosts}"
# The gateway knows which install opened a connection by this name; a join adds its tag, so Telepy can tell the
# service that join installed from an older one still dialling.
case "$LOGIN_TAG" in *[!a-z0-9]*) fail "$CONF: LOGIN_TAG may only use lowercase letters and digits" ;; esac
LOGIN="$GATEWAY_USER-$INSTALL_ID${LOGIN_TAG:+.$LOGIN_TAG}"

q() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
# A URL without its user:password part, for anything that is shown.
masked() { printf '%s' "$1" | sed -E 's#^([A-Za-z][A-Za-z0-9+.-]*://)?[^/]*@#\1***@#'; }
# Repeated lines of one key, one value per line.
values() { sed -n "s/^$1=//p" "$CONF"; }

# --- carrier: SSH inside a WebSocket to the web port (the SSH port first when the way in is automatic) --------
carrier_args() {
    [ -n "$CARRIER" ] || fail "$CONF has no CARRIER line, but the way in is $WAY"
    [ -n "$WS_URL" ] || fail "$CONF has no WS_URL line, but the way in is $WAY"
    set --
    while IFS= read -r a; do [ -n "$a" ] && set -- "$@" "$a"; done <<EOF
$(values CARRIER_ARG)
EOF
    [ -z "$HTTP_PROXY_URL" ] || set -- "$@" --proxy "$HTTP_PROXY_URL"
    [ "$WAY" != auto ] || set -- "$@" --tcp "$GATEWAY_HOST:$GATEWAY_PORT"
    set -- "$@" "$WS_URL"
    carrier_run "$@"
}

# --- the tunnel's command -----------------------------------------------------------------------------------
# Leaves the arguments in "$@" of the caller through `eval set -- "$ARGS"` (each one quoted): sh has no arrays.
ARGS=""
NO_FORWARD=0
add() { for a in "$@"; do ARGS="$ARGS $(q "$a")"; done; }
extra_args() {
    while IFS= read -r a; do [ -n "$a" ] && add "$a"; done <<EOF
$(values ARG)
EOF
}
proxy_through_carrier() { printf '/bin/sh %s carrier' "$(q "$SELF")"; }

build() {
    ARGS=""
    case "$CLIENT" in
        openssh)
            add -NT -o ExitOnForwardFailure=yes
            [ -z "$KEEPALIVE" ] || add -o "ServerAliveInterval=$KEEPALIVE"
            [ -z "$KEEPALIVE_COUNT" ] || add -o "ServerAliveCountMax=$KEEPALIVE_COUNT"
            [ "$TCP_KEEPALIVE" != yes ] || add -o TCPKeepAlive=yes
            extra_args
            add -o BatchMode=yes -o "StrictHostKeyChecking=$HOST_KEY_CHECK" -o "UserKnownHostsFile=$KNOWN_HOSTS"
            [ -z "$HOST_KEY_ALIAS" ] || add -o "HostKeyAlias=$HOST_KEY_ALIAS"
            case "$WAY" in
                auto|websocket) add -o "ProxyCommand=$(proxy_through_carrier)" ;;
                *)
                    if [ -n "$PROXY_COMMAND" ]; then add -o "ProxyCommand=$PROXY_COMMAND"
                    elif [ -n "$PROXY_JUMP" ]; then add -J "$PROXY_JUMP"; fi ;;
            esac
            [ -z "$KEY" ] || add -o IdentitiesOnly=yes -i "$KEY"
            add -p "$GATEWAY_PORT"
            [ "$NO_FORWARD" = 1 ] || add -R "0:$FORWARD"
            add "$LOGIN@$GATEWAY_HOST" ;;
        dbclient)
            # -K: a keepalive every N s, the session ends after three unanswered. -I 0: no idle timeout. The host key
            # is pinned by name in the account's own known_hosts (dbclient has no other file).
            add -N -T -K "${KEEPALIVE:-30}" -I 0 -o ExitOnForwardFailure=yes
            extra_args
            case "$WAY" in
                auto|websocket) add -J "$(proxy_through_carrier)" ;;
                *) [ -z "$PROXY_COMMAND" ] || add -J "$PROXY_COMMAND" ;;
            esac
            [ -z "$KEY" ] || add -i "$KEY"
            add -p "$GATEWAY_PORT"
            [ "$NO_FORWARD" = 1 ] || add -R "0:$FORWARD"
            add "$LOGIN@$GATEWAY_HOST" ;;
        builtin)
            # It has no form without the forward: a run of it would be the tunnel itself.
            [ "$NO_FORWARD" != 1 ] || fail "the built-in client cannot be tried without its forward" 69
            need KEY
            add tunnel --identity "$KEY" --known-hosts "$KNOWN_HOSTS" --user "$LOGIN"
            case "$WAY" in
                ssh) add --server "$GATEWAY_HOST:$GATEWAY_PORT" ;;
                websocket) [ -n "$WS_URL" ] || fail "$CONF has no WS_URL line, but the way in is $WAY"; add --ws "$WS_URL" ;;
                auto) [ -n "$WS_URL" ] || fail "$CONF has no WS_URL line, but the way in is $WAY"; add --server "$GATEWAY_HOST:$GATEWAY_PORT" --ws "$WS_URL" ;;
                *) fail "$CONF: WAY is $WAY (auto, ssh or websocket)" ;;
            esac
            # A proxy is for the web port: straight to the SSH port there is none to go through.
            if [ -n "$HTTP_PROXY_URL" ] && [ "$WAY" != ssh ]; then add --proxy "$HTTP_PROXY_URL"; else add --no-proxy; fi
            [ -z "$USER_AGENT" ] || add --user-agent "$USER_AGENT"
            extra_args
            add --forward "0:$FORWARD" --keepalive "${KEEPALIVE:-30}" ;;
        *) fail "$CONF: CLIENT is $CLIENT (openssh, builtin or dbclient)" ;;
    esac
    case "$WAY" in auto|ssh|websocket) ;; *) fail "$CONF: WAY is $WAY (auto, ssh or websocket)" ;; esac
}

show() {
    printf '%s' "$CLIENT_BIN"
    show_next=""
    for a in "$@"; do
        # A proxy address may carry a password, with or without a scheme in front.
        case "$show_next:$a" in proxy:*@*|*:*://*@*) a=$(masked "$a") ;; esac
        show_next=""
        [ "$a" != --proxy ] || show_next=proxy
        printf ' %s' "$a"
    done
    printf '\n'
}

# --- the loop: for a machine with no service manager. It supervises one client at a time and ends with it. ----
# Is this pid a loop of this very install? A pid file outlives a power cut, and after the reboot its number may
# belong to anything: only a process that runs this launcher counts.
is_my_loop() {
    case "$1" in ""|*[!0-9]*) return 1 ;; esac
    kill -0 "$1" 2>/dev/null || return 1
    if [ -r "/proc/$1/cmdline" ]; then iml_args=$(tr '\000' ' ' < "/proc/$1/cmdline" 2>/dev/null)
    else iml_args=$(ps -o args= -p "$1" 2>/dev/null); fi
    case "$iml_args" in *"telepy-$INSTALL_ID.sh"*) return 0 ;; esac
    return 1
}
CHILD=""
stop_loop() {
    trap - TERM INT HUP
    if [ -n "$CHILD" ]; then
        kill "$CHILD" 2>/dev/null
        wait "$CHILD" 2>/dev/null
    fi
    rm -f "$PIDFILE"
    exit 0
}
run_loop() {
    PIDFILE="$DIR/telepy-$INSTALL_ID.pid"
    # One loop per install: an earlier one that is still alive keeps the tunnel, and this one leaves.
    if [ -f "$PIDFILE" ]; then
        old=$(cat "$PIDFILE" 2>/dev/null)
        if [ "$old" != "$$" ] && is_my_loop "$old"; then exit 0; fi
    fi
    printf '%s\n' "$$" > "$PIDFILE"
    trap stop_loop TERM INT HUP
    while :; do
        # Gone = uninstalled: stop quietly instead of retrying a tunnel that no longer exists.
        [ -f "$CONF" ] && [ -f "$SELF" ] || stop_loop
        "$CLIENT_BIN" "$@" </dev/null >/dev/null 2>&1 &
        CHILD=$!
        wait "$CHILD" 2>/dev/null
        CHILD=""
        sleep 10 &
        CHILD=$!
        wait "$CHILD" 2>/dev/null
        CHILD=""
    done
}

# --- uninstall: this install's service and files; the key and the authorized_keys line stay ------------------
# A system service's file is root's: this script is run by the account it belongs to and asks for sudo itself for
# those few commands (root does not run a launcher another account can change).
as_root() {
    if [ "$(id -u 2>/dev/null)" = 0 ]; then "$@"
    elif command -v sudo >/dev/null 2>&1; then sudo "$@"
    else "$@"; fi
}
uninstall() {
    case "$SERVICE" in
        systemd)
            as_root systemctl disable --now "$SERVICE_NAME" >/dev/null 2>&1
            as_root rm -f "$SERVICE_FILE"
            as_root systemctl daemon-reload >/dev/null 2>&1 ;;
        systemd-user)
            systemctl --user disable --now "$SERVICE_NAME" >/dev/null 2>&1
            rm -f "$SERVICE_FILE"
            systemctl --user daemon-reload >/dev/null 2>&1 ;;
        launchd)
            case "$SERVICE_FILE" in
                /Library/*) as_root launchctl bootout "system/$SERVICE_NAME" >/dev/null 2>&1; as_root rm -f "$SERVICE_FILE" ;;
                *) launchctl bootout "gui/$(id -u)/$SERVICE_NAME" >/dev/null 2>&1 || launchctl bootout "user/$(id -u)/$SERVICE_NAME" >/dev/null 2>&1; rm -f "$SERVICE_FILE" ;;
            esac ;;
        procd)
            as_root "$SERVICE_FILE" stop >/dev/null 2>&1
            as_root "$SERVICE_FILE" disable >/dev/null 2>&1
            as_root rm -f "$SERVICE_FILE" ;;
        loop)
            if command -v crontab >/dev/null 2>&1 && crontab -l 2>/dev/null | grep -qF -- "$SELF"; then
                crontab -l 2>/dev/null | grep -vF -- "$SELF" | crontab -
            fi
            pid=$(cat "$DIR/telepy-$INSTALL_ID.pid" 2>/dev/null)
            if is_my_loop "$pid"; then kill "$pid" 2>/dev/null; fi ;;
        docker|compose)
            command -v docker >/dev/null 2>&1 || fail "there is no docker command here to stop the container $SERVICE_NAME with" 69
            # The engine the install used, whichever one is the default now. An account that may not use it goes through
            # sudo, as the install did. By the install's label, whatever the container is called now.
            dk="docker${DOCKER_AT:+ -H $DOCKER_AT}"
            $dk ps -q >/dev/null 2>&1 || dk="as_root $dk"
            ids=$($dk ps -aq --filter "label=telepy.install=$INSTALL_ID" 2>/dev/null) || fail "Docker does not answer; the container $SERVICE_NAME and its files were left" 69
            for c in $ids; do $dk rm -f "$c" >/dev/null 2>&1; done
            ids=$($dk ps -aq --filter "label=telepy.install=$INSTALL_ID" 2>/dev/null) && [ -z "$ids" ] || fail "could not remove the container $SERVICE_NAME" 77
            [ -z "$SERVICE_FILE" ] || rm -f "$SERVICE_FILE" ;;
        *) fail "$CONF: SERVICE is $SERVICE, so this script does not know how to stop it" ;;
    esac
    if [ "$SERVICE" != loop ] && [ -n "$SERVICE_FILE" ] && [ -e "$SERVICE_FILE" ]; then
        fail "could not remove $SERVICE_FILE (it needs root: run this again from an account that may use sudo)" 77
    fi
    # dbclient pinned the gateway in the account's own known_hosts: only the lines this install added go.
    if [ -n "$DBCLIENT_KNOWN_HOSTS" ] && [ -f "$DBCLIENT_KNOWN_HOSTS" ]; then
        values KNOWN_HOSTS_LINE > "$DBCLIENT_KNOWN_HOSTS.telepy-lines"
        if [ -s "$DBCLIENT_KNOWN_HOSTS.telepy-lines" ]; then
            grep -vxF -f "$DBCLIENT_KNOWN_HOSTS.telepy-lines" "$DBCLIENT_KNOWN_HOSTS" > "$DBCLIENT_KNOWN_HOSTS.telepy-tmp"
            cat "$DBCLIENT_KNOWN_HOSTS.telepy-tmp" > "$DBCLIENT_KNOWN_HOSTS"
        fi
        rm -f "$DBCLIENT_KNOWN_HOSTS.telepy-tmp" "$DBCLIENT_KNOWN_HOSTS.telepy-lines"
    fi
    base="$DIR/telepy-$INSTALL_ID"
    # The copy a replacement keeps, when one was cut off.
    [ ! -d "$base.before" ] || { ( cd "$base.before" && rm -f ./telepy-* ); rmdir "$base.before"; }
    rm -f "$base.known_hosts" "$base-ws.bin" "$base-ws.py" "$base.pid" "$CONF" "$SELF"
    printf 'Stopped the tunnel and removed its files.'
    [ -z "$KEY" ] || printf ' The key %s and the Telepy line in authorized_keys were kept; delete them if you no longer need them.' "$KEY"
    printf '\n'
}

case "${1:-run}" in
    carrier)
        # Nothing but the carrier's own bytes may reach stdout, and stdin stays the SSH client's.
        carrier_run() { [ -z "$USER_AGENT" ] || { TELEPY_USER_AGENT=$USER_AGENT; export TELEPY_USER_AGENT; }; exec "$CARRIER" "$@"; }
        carrier_args ;;
    show)
        build
        eval "set -- $ARGS"
        show "$@"
        case "$CLIENT:$WAY" in
            openssh:auto|openssh:websocket|dbclient:auto|dbclient:websocket)
                carrier_run() { CLIENT_BIN=$CARRIER; printf 'through: '; show "$@"; }
                carrier_args ;;
        esac ;;
    uninstall) uninstall ;;
    try)
        # Without the -R this run can never be counted as the tunnel or become a handover's standby.
        NO_FORWARD=1
        build
        eval "set -- $ARGS"
        exec "$CLIENT_BIN" "$@" ;;
    run)
        build
        eval "set -- $ARGS"
        if [ "$SERVICE" = loop ]; then run_loop "$@"; fi
        exec "$CLIENT_BIN" "$@" ;;
    *) fail "unknown command: $1 (run, show, try, carrier, uninstall)" 64 ;;
esac
