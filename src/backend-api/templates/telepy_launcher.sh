#!/bin/sh
# Telepy tunnel launcher (format 1). The same file on every machine: everything that differs is in the .install
# file next to it (same name, KEY=VALUE lines), which is read, never executed.
#
#   sh telepy-<id>.sh             run the tunnel (what the service starts)
#   sh telepy-<id>.sh show        print the command it would run, and stop
#   sh telepy-<id>.sh try         run that command once in the foreground without its forward, to see why it fails
#   sh telepy-<id>.sh carrier     the way to Telepy for the SSH client's ProxyCommand (not for people)
#   sh telepy-<id>.sh uninstall   stop the tunnel's service and remove this install's files; at a terminal it then asks
#                                 about Telepy's login key in authorized_keys and the tunnel's own key, which
#                                 otherwise stay (--keys removes both without asking, --keep-keys keeps both)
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
HTTP_PROXY_URL="" DBCLIENT_KNOWN_HOSTS="" DOCKER_AT="" TUNNEL_ID="" SERVER="" AUTH_FILE=""
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in ""|"#"*) continue ;; esac
    key=${line%%=*}
    val=${line#*=}
    case "$key" in
        FORMAT) FORMAT=$val ;;
        INSTALL_ID) INSTALL_ID=$val ;;
        TUNNEL_ID) TUNNEL_ID=$val ;;
        SERVER) SERVER=$val ;;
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
        AUTHORIZED_KEYS) AUTH_FILE=$val ;;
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
# 1 = not the tunnel: log in once and tell Telepy that the tunnel was removed here (the uninstall).
LEAVE=0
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
            if [ "$LEAVE" = 1 ]; then add -T -o ConnectTimeout=15; else add -NT -o ExitOnForwardFailure=yes; fi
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
            add "$LOGIN@$GATEWAY_HOST"
            [ "$LEAVE" != 1 ] || add telepy-leave ;;
        dbclient)
            # -K: a keepalive every N s, the session ends after three unanswered. -I 0: no idle timeout. The host key
            # is pinned by name in the account's own known_hosts (dbclient has no other file).
            if [ "$LEAVE" = 1 ]; then add -T; else add -N -T -K "${KEEPALIVE:-30}" -I 0 -o ExitOnForwardFailure=yes; fi
            extra_args
            case "$WAY" in
                auto|websocket) add -J "$(proxy_through_carrier)" ;;
                *) [ -z "$PROXY_COMMAND" ] || add -J "$PROXY_COMMAND" ;;
            esac
            [ -z "$KEY" ] || add -i "$KEY"
            add -p "$GATEWAY_PORT"
            [ "$NO_FORWARD" = 1 ] || add -R "0:$FORWARD"
            add "$LOGIN@$GATEWAY_HOST"
            [ "$LEAVE" != 1 ] || add telepy-leave ;;
        builtin)
            # It has no form without the forward (a run of it would be the tunnel itself), except to say it leaves.
            [ "$NO_FORWARD" != 1 ] || [ "$LEAVE" = 1 ] || fail "the built-in client cannot be tried without its forward" 69
            need KEY
            add tunnel
            [ "$LEAVE" != 1 ] || add --leave
            add --identity "$KEY" --known-hosts "$KNOWN_HOSTS" --user "$LOGIN"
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
            [ "$LEAVE" = 1 ] || add --forward "0:$FORWARD"
            add --keepalive "${KEEPALIVE:-30}" ;;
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

# --- uninstall: this install's service and files; then the two things that outlive it -------------------------
# A system service's file is root's: this script is run by the account it belongs to and asks for sudo itself for
# those few commands (root does not run a launcher another account can change).
as_root() {
    if [ "$(id -u 2>/dev/null)" = 0 ]; then "$@"
    elif command -v sudo >/dev/null 2>&1; then sudo "$@"
    else "$@"; fi
}

# What outlives the install: Telepy's login key in the account's authorized_keys (this tunnel's service key: with it
# this Telepy server can log in here) and the tunnel's own key. Both stay unless the person says otherwise, with
# --keys or a yes at a terminal. Neither goes while something else here still uses the tunnel's key, and a key Telepy
# did not make is never touched.
KEYS_MODE=ask
LEFT_UNDONE=0
can_ask() { [ -t 0 ] && [ -t 2 ]; }
# Is this one to be decided now (told to remove, or a person is there to ask)? Else it is kept without a look.
decides() { [ "$KEYS_MODE" = remove ] || { [ "$KEYS_MODE" = ask ] && can_ask; }; }
agree() {
    case "$KEYS_MODE" in remove) return 0 ;; keep) return 1 ;; esac
    # Only a person who can see the question is asked; a bare Enter and the end of the input are a no.
    can_ask || return 1
    printf '%s [y/N] ' "$1" >&2 || return 1
    IFS= read -r agree_answer || { printf '\n' >&2; return 1; }
    case "$agree_answer" in y|Y|yes|Yes|YES) return 0 ;; esac
    return 1
}

# --- what else here uses the tunnel's key ---------------------------------------------------------------------
# A key identifies its tunnel, and one key file may serve two Telepy servers. So whatever else names the key file
# still needs the key, and when it also dials this gateway it is this very tunnel installed a second time, which
# needs Telepy's login key too. Looked at: other installs' settings (also beside a launcher that a service, a job or
# the crontab names, wherever it is), telepy scripts and service files, the crontab, and what is running. What
# cannot be read counts as "may use it". Sets KEY_USER and LINE_USER to who (empty: nobody found).
#
# Does the text in file $1 name the key file? Every word that holds the key's file name is looked at: an absolute
# path is the key when it is the same file (another account's key has the same name). Any other spelling (~, $HOME,
# a relative path) may be the key when the text is a file's; in a running program's command line ($2 = running) the
# shell has already expanded those, so only an absolute path counts there.
TAB=$(printf '\t')
names_key() {
    [ -n "$KEY_NAME" ] || return 1
    grep -qF -- "$KEY_NAME" "$1" 2>/dev/null || return 1
    nk_is=1; nk_seen=0
    set -f
    for nk in $(grep -o "[^] $TAB\"'=<>:,;()[]*$KEY_NAME[A-Za-z0-9_.-]*" "$1" 2>/dev/null); do
        nk_seen=1
        case "$nk" in
            /*) if [ "$nk" -ef "$KEY" ]; then nk_is=0; fi ;;
            *) [ "$2" = running ] || nk_is=0 ;;
        esac
    done
    set +f
    # The name is there but no word of it could be taken out: it may be the key.
    [ "$nk_seen" = 1 ] || [ "$2" = running ] || nk_is=0
    return "$nk_is"
}
# The launchers of the settings layout that the text in file $1 starts, one a line.
launchers_in() { grep -o "/[^] $TAB\"'<>[]*telepy-[a-z0-9]*\.sh" "$1" 2>/dev/null; }
others_note() {
    [ -n "$KEY_USER" ] || KEY_USER=$1
    [ "$2" != 1 ] || [ -n "$LINE_USER" ] || LINE_USER=$1
}
others_settings() {
    [ -f "$1" ] && [ "$1" != "$CONF" ] || return 0
    os_same=0
    os_port=$(sed -n 's/^GATEWAY_PORT=//p' "$1" 2>/dev/null | tail -n 1)
    if grep -qxF -- "GATEWAY_HOST=$GATEWAY_HOST" "$1" 2>/dev/null && [ "${os_port:-22}" = "$GATEWAY_PORT" ]; then os_same=1; fi
    if names_key "$1"; then others_note "the install $1 still uses it" "$os_same"; fi
    # The same login key on record: the same tunnel, whatever key file it names.
    os_line=$(sed -n 's/^AUTHORIZED_KEYS_LINE=//p' "$1" 2>/dev/null | head -n 1)
    os_body=${os_line#* }
    if [ -n "$AK_BODY" ] && [ "${os_line%% *}" = "$AK_TYPE" ] && [ "${os_body%% *}" = "$AK_BODY" ]; then
        [ -n "$LINE_USER" ] || LINE_USER="the install $1 still uses it"
    fi
}
# A script, a service file, the crontab's text ($2: what to call it).
others_text() {
    [ -f "$1" ] || return 0
    case "$1" in "$SELF"|"$CONF"|"$KEY"|"$KEY".*|*.install|*-ws.bin|*.pid) return 0 ;; esac
    if names_key "$1"; then
        ot_same=0; if grep -qF -- "$GATEWAY_HOST" "$1" 2>/dev/null; then ot_same=1; fi
        others_note "${2:-$1} still uses it" "$ot_same"
    fi
    # A service or job of the settings layout names only its launcher: the settings beside that say the rest.
    set -f
    for ot_l in $(launchers_in "$1"); do others_settings "${ot_l%.sh}.install"; done
    set +f
}
others() {
    KEY_USER=""; LINE_USER=""
    KEY_NAME=""; [ -z "$KEY" ] || KEY_NAME=$(basename "$KEY")
    for f in "$DIR"/telepy-*.install "$HOME/.ssh"/telepy-*.install; do others_settings "$f"; done
    for f in "$DIR"/telepy-* "$HOME/.ssh"/telepy-* /etc/systemd/system/telepy-*.service /usr/lib/systemd/system/telepy-*.service \
        /lib/systemd/system/telepy-*.service "$HOME"/.config/systemd/user/telepy-*.service /Library/LaunchDaemons/com.telepy.*.plist \
        "$HOME"/Library/LaunchAgents/com.telepy.*.plist /etc/init.d/telepy-*; do others_text "$f"; done
    o_tmp="$DIR/telepy-$INSTALL_ID.others"
    if command -v crontab >/dev/null 2>&1 && ( umask 077; crontab -l > "$o_tmp" ) 2>/dev/null; then others_text "$o_tmp" "a crontab line"; fi
    # What is running. This install's own client has ended by now (the service was stopped and waited for).
    # (In a subshell: a redirection that fails on a bare `:` ends the shell itself.)
    ( : > "$o_tmp"; : > "$o_tmp.hits" ) 2>/dev/null
    if [ ! -w "$o_tmp" ] || [ ! -w "$o_tmp.hits" ]; then
        others_note "what is running here could not be listed, so a program may still use it" 1
    elif [ -r /proc/self/cmdline ]; then
        # One search over every command line, then a closer look at the few that hold the key's name.
        if [ -n "$KEY_NAME" ]; then
            for o_p in $(grep -lF -- "$KEY_NAME" /proc/[0-9]*/cmdline 2>/dev/null); do
                o_p=${o_p%/cmdline}
                { printf '%s ' "${o_p#/proc/}"; tr '\000' ' ' < "$o_p/cmdline"; printf '\n'; } >> "$o_tmp.hits" 2>/dev/null
            done
        fi
    else
        { ps -axww -o pid=,args= 2>/dev/null || ps -ax -o pid=,args= 2>/dev/null; } | sed 's/^ *//' > "$o_tmp" 2>/dev/null
        if [ ! -s "$o_tmp" ]; then others_note "what is running here could not be listed, so a program may still use it" 1
        elif [ -n "$KEY_NAME" ]; then grep -F -- "$KEY_NAME" "$o_tmp" > "$o_tmp.hits" 2>/dev/null; fi
    fi
    if [ -s "$o_tmp.hits" ]; then
        while IFS= read -r o_line; do
            printf '%s\n' "$o_line" > "$o_tmp.one"
            if names_key "$o_tmp.one" running; then
                o_same=0; case "$o_line" in *"$GATEWAY_HOST"*) o_same=1 ;; esac
                others_note "the running process ${o_line%% *} still uses it" "$o_same"
            fi
        done < "$o_tmp.hits"
    fi
    rm -f "$o_tmp" "$o_tmp.hits" "$o_tmp.one"
}

# --- Telepy's login key in authorized_keys ---------------------------------------------------------------------
# A line's key is the first key type on it and the word after (options may come before, a comment after; the
# comment may have been rewritten since, and may itself mention another key). A line ending in CR counts too.
AK_AWK='function key_at(line,   n, f, i) {
    sub(/\r$/, "", line); sub(/^[ \t]+/, "", line)
    if (line == "" || substr(line, 1, 1) == "#") return 0
    n = split(line, f, /[ \t]+/)
    for (i = 1; i < n; i++) if (f[i] ~ /^(ssh-|ecdsa-|sk-)/) { T = f[i]; B = f[i + 1]; return 1 }
    return 0
}
'
ak_count() { awk -v t="$AK_TYPE" -v b="$AK_BODY" "$AK_AWK"'key_at($0) && T == t && B == b { n++ } END { print n + 0 }' "$1" 2>/dev/null; }
lines_of() { awk 'END { print NR + 0 }' "$1" 2>/dev/null; }
# Byte for byte the same?
same() {
    if command -v cmp >/dev/null 2>&1; then cmp -s "$1" "$2"; return; fi
    [ "$(wc -c < "$1")" = "$(wc -c < "$2")" ] && awk 'NR == FNR { a[NR] = $0; n = NR; next } a[FNR] != $0 { bad = 1 } END { exit (bad || n != FNR) }' "$1" "$2"
}
# The file is read and written as this account when it may, else through sudo (a file root keeps for the account).
ak_read() { if [ "$AK_ROOT" = 1 ]; then as_root cat "$AUTH_FILE"; else cat "$AUTH_FILE"; fi; }
ak_write() { if [ "$AK_ROOT" = 1 ]; then as_root tee "$AUTH_FILE" >/dev/null; else cat > "$AUTH_FILE"; fi; }
# Takes the key's lines out of the file. 0 = done (AK_GONE is how many lines went, 0 when it was not there);
# 1 = nothing changed; 2 = the file is not what it was and AK_BACKUP holds its text.
# Rewritten in place, so the file keeps its owner, its mode and, where it is a link, its place. Every other byte
# stays: the new text is checked before it is written, the file is compared with it after, and a write that went
# wrong is put back from the copy.
ak_remove() {
    AK_GONE=0; AK_BACKUP=""
    AK_ROOT=0
    if [ ! -r "$AUTH_FILE" ] || [ ! -w "$AUTH_FILE" ]; then
        # Asked for first: whatever sudo has to ask comes before the file is read, not between reading and writing.
        AK_ROOT=1; as_root true >/dev/null 2>&1 || return 1
    fi
    ak_t="$DIR/telepy-$INSTALL_ID.authorized"
    ( umask 077; ak_read > "$ak_t.old" ) 2>/dev/null || { rm -f "$ak_t.old"; return 1; }
    ak_n=$(ak_count "$ak_t.old")
    if [ "${ak_n:-0}" = 0 ]; then rm -f "$ak_t.old"; return 0; fi
    ak_all=$(lines_of "$ak_t.old")
    # A last line without its newline stays without it.
    ak_nl=1; [ -z "$(tail -c 1 "$ak_t.old")" ] || ak_nl=0
    ( umask 077; awk -v t="$AK_TYPE" -v b="$AK_BODY" -v all="$ak_all" -v nl="$ak_nl" "$AK_AWK"'{ if (!(key_at($0) && T == t && B == b)) printf "%s%s", $0, (NR == all && !nl) ? "" : "\n" }' "$ak_t.old" > "$ak_t.new" ) 2>/dev/null
    ak_rc=1
    if [ "$(lines_of "$ak_t.new")" = "$((ak_all - ak_n))" ] && [ "$(ak_count "$ak_t.new")" = 0 ] \
        && ( umask 077; ak_read > "$ak_t.now" ) 2>/dev/null && same "$ak_t.now" "$ak_t.old"; then
        ak_write < "$ak_t.new" 2>/dev/null
        if ( umask 077; ak_read > "$ak_t.now" ) 2>/dev/null && same "$ak_t.now" "$ak_t.new"; then
            ak_rc=0; AK_GONE=$ak_n
        else
            ak_write < "$ak_t.old" 2>/dev/null
            if ( umask 077; ak_read > "$ak_t.now" ) 2>/dev/null && same "$ak_t.now" "$ak_t.old"; then ak_rc=1
            else ak_rc=2; AK_BACKUP="$ak_t.old"; fi
        fi
    fi
    rm -f "$ak_t.new" "$ak_t.now"
    [ "$ak_rc" = 2 ] || rm -f "$ak_t.old"
    return "$ak_rc"
}
login_key() {
    AK_TYPE=${AK_LINE%% *}
    AK_BODY=${AK_LINE#* }; AK_BODY=${AK_BODY%% *}
    case "$AK_TYPE" in ssh-*|ecdsa-*|sk-*) ;; *) AK_LINE="" ;; esac
    case "$AK_TYPE" in *[!A-Za-z0-9@._-]*) AK_LINE="" ;; esac
    case "$AK_BODY" in ""|*[!A-Za-z0-9+/=]*) AK_LINE="" ;; esac
    [ -n "$AK_LINE" ] || { AK_TYPE=""; AK_BODY=""; }
    if [ -z "$AK_LINE" ] || [ -z "$AUTH_FILE" ]; then
        # An install from before the line was recorded: which line is Telepy's cannot be told from here.
        printf "Telepy's login key in authorized_keys was kept: this install has no record of which line it is%s. Remove it yourself if you no longer need it.\n" "${TUNNEL_ID:+ (its comment is telepy-tunnel-$TUNNEL_ID)}"
        return 0
    fi
    # Not there (as far as this account can see): nothing to say.
    if [ ! -e "$AUTH_FILE" ]; then return 0; fi
    if [ -r "$AUTH_FILE" ] && [ "$(ak_count "$AUTH_FILE")" = 0 ]; then return 0; fi
    if ! decides; then
        printf "Kept Telepy's login key in %s. To remove it later, delete this line: %s\n" "$AUTH_FILE" "$AK_LINE"
        return 0
    fi
    others
    if [ -z "$LINE_USER" ] && agree "Telepy's login key is still in $AUTH_FILE: with it this Telepy server can log in to this account. Remove it?"; then
        # Asking took time: look again before the file is touched.
        others
        if [ -z "$LINE_USER" ]; then
            ak_remove
            case "$?:$AK_GONE" in
                0:0) ;;
                0:*) printf "Removed Telepy's login key from %s.\n" "$AUTH_FILE" ;;
                2:*) LEFT_UNDONE=1; printf "%s could not be rewritten and is not what it was: its text from before is in %s. Put it back, then remove this line yourself: %s\n" "$AUTH_FILE" "$AK_BACKUP" "$AK_LINE" ;;
                *) LEFT_UNDONE=1; printf "Could not change %s. Remove this line yourself: %s\n" "$AUTH_FILE" "$AK_LINE" ;;
            esac
            return 0
        fi
    fi
    if [ -n "$LINE_USER" ]; then printf "Kept Telepy's login key in %s: it is the same tunnel, and %s.\n" "$AUTH_FILE" "$LINE_USER"
    else printf "Kept Telepy's login key in %s. To remove it later, delete this line: %s\n" "$AUTH_FILE" "$AK_LINE"; fi
}
tunnel_key() {
    [ -n "$KEY" ] && [ -f "$KEY" ] || return 0
    # The join names the keys it makes telepy_tunnel_<kind>; any other key was the person's before Telepy came.
    case "$(basename "$KEY")" in
        telepy_tunnel_*) ;;
        *) printf 'Kept the key %s: Telepy did not make it.\n' "$KEY"; return 0 ;;
    esac
    if decides; then
        others
        if [ -z "$KEY_USER" ] && agree "The tunnel's own key $KEY is still here. With it, joining again brings back the same tunnel; without it a join makes a new one. Delete it?"; then
            others
            if [ -z "$KEY_USER" ]; then
                rm -f "$KEY" "$KEY.pub" 2>/dev/null
                if [ -e "$KEY" ]; then LEFT_UNDONE=1; printf 'Could not delete the key %s.\n' "$KEY"
                else printf 'Deleted the key %s.\n' "$KEY"; fi
                # A machine that changed its SSH client keeps the key in the other client's format too.
                for tk_f in "$(dirname "$KEY")"/telepy_tunnel_*; do
                    case "$tk_f" in *.pub) continue ;; esac
                    [ ! -f "$tk_f" ] || printf 'Another key file of Telepy is still there: %s. A join would use it, and it may be the same key in another format: delete it too for a new tunnel.\n' "$tk_f"
                done
                return 0
            fi
        fi
        if [ -n "$KEY_USER" ]; then printf 'Kept the key %s: %s.\n' "$KEY" "$KEY_USER"; return 0; fi
    fi
    printf 'Kept the key %s: joining again with it brings back the same tunnel. Delete it and %s.pub when you no longer need them.\n' "$KEY" "$KEY"
}
# --- telling Telepy ---------------------------------------------------------------------------------------------
# From its side a tunnel that was uninstalled here looks like any other that is offline. So, once the service is
# stopped, this logs in one more time with the tunnel's key and says so (the one word the gateway takes from a
# tunnel's key). Telepy only notes it on the tunnel, for whoever owns it to see; the tunnel itself stays until they
# delete it, and the note goes by itself if the tunnel connects again. Nothing here depends on it: no answer within
# 25 s, an older Telepy, no way out to the network all just leave TOLD empty.
# Sets TOLD to Telepy's answer: noted, known (it knew), connected (it still sees the tunnel up), other (not the
# tunnel's current install), failed, or empty.
tell_telepy() {
    TOLD=""
    # A container's client is inside it, and the container is gone by now.
    case "$SERVICE" in docker|compose) return 0 ;; esac
    command -v "$CLIENT_BIN" >/dev/null 2>&1 || return 0
    # In a subshell first: a setting the command cannot be built from ends that, not the uninstall.
    ( LEAVE=1; NO_FORWARD=1; build ) >/dev/null 2>&1 || return 0
    LEAVE=1; NO_FORWARD=1
    build
    LEAVE=0; NO_FORWARD=0
    eval "set -- $ARGS"
    tt_out="$DIR/telepy-$INSTALL_ID.told"
    ( umask 077; : > "$tt_out" ) 2>/dev/null || return 0
    "$CLIENT_BIN" "$@" </dev/null > "$tt_out" 2>/dev/null &
    tt_pid=$!
    # Its own output goes nowhere, so a caller reading this script's output is not kept waiting by it.
    ( sleep 25; kill "$tt_pid" 2>/dev/null ) </dev/null >/dev/null 2>&1 &
    tt_guard=$!
    wait "$tt_pid" 2>/dev/null
    kill "$tt_guard" 2>/dev/null
    TOLD=$(sed -n 's/^TELEPY|left|\([a-z]*\).*/\1/p' "$tt_out" 2>/dev/null | head -n 1)
    rm -f "$tt_out"
}

# --- the gateway's host key, for dbclient -----------------------------------------------------------------------
# dbclient reads only the account's own known_hosts, so every tunnel of the account reads the same lines there. The join
# put the gateway's host keys in, and only the settings of the install that added a line list it (KNOWN_HOSTS_LINE=...).
# forget_pins <settings file> <text> takes out what those settings list and no other line. One that another install here
# still dials the same gateway by stays; that install lists it from now on, so it goes with that one.
# <text>: whatever starts programs here (service files, jobs, what is running). An install may keep its files in any
# folder (--ssh-dir), so every folder that <text> names a Telepy file in is looked in, besides the known ones.
# Settings this account cannot read don't count: their tunnel runs as another account and reads that one's known_hosts.
# Sets PINS_AT (the known_hosts), PINS (gone, failed, or empty: none had to go), PINS_FOR (the settings that still need
# some) and PINS_OLD (only when the file could be neither changed nor put back: the copy of what it was).
# The script that deletes a tunnel from Telepy runs this same function.
forget_pins() {
    PINS=""; PINS_FOR=""; PINS_OLD=""
    # The last one counts, as when the launcher reads them.
    fp_last() { sed -n "s/^$1=//p" "$2" 2>/dev/null | tail -n 1; }
    PINS_AT=$(fp_last DBCLIENT_KNOWN_HOSTS "$1")
    [ -n "$PINS_AT" ] && [ -f "$PINS_AT" ] || return 0
    # A folder's name may hold spaces, in quotes or not, so where a path begins can't be told: every "/" before the file's
    # name is tried, and one that begins no path leads to no folder.
    fp_dirs=$(printf '%s\n' "$2" | LC_ALL=C awk '{
        while ((at = index($0, "/telepy")) > 0) {
            for (i = 1; i < at; i++) if (substr($0, i, 1) == "/") print substr($0, i, at - i)
            $0 = substr($0, at + 7)
        }
    }' | sort -u)
    # <gateway>|<settings file> of every other install that reads this same known_hosts, or doesn't say which one.
    fp_users=$(printf '%s\n' "${1%/*}" "${PINS_AT%/*}" "$HOME/.ssh" "$fp_dirs" | while IFS= read -r fp_d; do
        for fp_f in "$fp_d"/telepy-*.install; do
            [ -n "$fp_d" ] && [ -r "$fp_f" ] && [ "${fp_f##*/}" != "${1##*/}" ] || continue
            # (With the opening bracket: bash 3.2 loses count of one in a case inside $( ).)
            case "$(fp_last CLIENT "$fp_f")" in (dbclient*) ;; (*) continue ;; esac
            fp_at=$(fp_last DBCLIENT_KNOWN_HOSTS "$fp_f")
            [ -z "$fp_at" ] || [ "$fp_at" -ef "$PINS_AT" ] || continue
            fp_gw=$(fp_last GATEWAY_HOST "$fp_f")
            # GATEWAY=user@host:port is how a join up to 2.40 wrote it.
            [ -n "$fp_gw" ] || fp_gw=$(fp_last GATEWAY "$fp_f" | sed -n 's/^[^@]*@\(.*\):[0-9]*$/\1/p')
            printf '%s|%s\n' "$fp_gw" "$fp_f"
        done
    done)
    fp_go=""
    while IFS= read -r fp_line; do
        [ -n "$fp_line" ] || continue
        fp_heir=$(printf '%s\n' "$fp_users" | awk -F '|' -v gw="${fp_line%% *}" '$1 == gw { print substr($0, length($1) + 2); exit }')
        if [ -z "$fp_heir" ]; then
            fp_go="$fp_go$fp_line
"
            continue
        fi
        [ -z "$(tail -c 1 "$fp_heir")" ] || printf '\n' >> "$fp_heir"
        grep -q '^DBCLIENT_KNOWN_HOSTS=' "$fp_heir" || printf 'DBCLIENT_KNOWN_HOSTS=%s\n' "$PINS_AT" >> "$fp_heir"
        grep -qxF -- "KNOWN_HOSTS_LINE=$fp_line" "$fp_heir" || printf 'KNOWN_HOSTS_LINE=%s\n' "$fp_line" >> "$fp_heir"
        case " $PINS_FOR " in *" $fp_heir "*) ;; *) PINS_FOR="$PINS_FOR $fp_heir" ;; esac
    done 2>/dev/null <<FP_LISTED
$(sed -n 's/^KNOWN_HOSTS_LINE=//p' "$1")
FP_LISTED
    [ -n "$fp_go" ] || return 0
    # In place, so the file keeps its owner, its mode and, where it is a link, its place. A copy is made first and goes back
    # when the write fails (a full disk). Nothing is written when the copy is not whole, or somebody else changed the file.
    PINS=failed; fp_old="$PINS_AT.telepy-$$"
    [ ! -e "$fp_old" ] || fp_old="$fp_old.$(date +%s)"
    fp_same() { [ "$(cat "$PINS_AT"; echo x)" = "$(cat "$fp_old"; echo x)" ]; }
    {
        if ( umask 077; cat "$PINS_AT" > "$fp_old" ); then
            # Each listed line goes once: a second one like it is the owner's. What comes last is an x and how many went, so
            # a text that was cut short can be told.
            fp_new=$(FP_GO=$fp_go LC_ALL=C awk '
                BEGIN { for (i = split(ENVIRON["FP_GO"], go, "\n"); i > 0; i--) if (go[i] != "") gone[go[i]]++ }
                gone[$0] > 0 { gone[$0]--; n++; next }
                { print }
                END { printf "x%d", n }' "$fp_old")
            fp_n=${fp_new##*x}; fp_new=${fp_new%x*}
            if ! fp_same; then :
            elif [ "$fp_n" = 0 ]; then PINS=""
            elif [ "${fp_n:-0}" -gt 0 ]; then
                # (Written by cat: what a shell's own printf could not write, bash prints later.)
                printf '%s' "$fp_new" | cat > "$PINS_AT"
                if [ "$(cat "$PINS_AT"; echo x)" = "${fp_new}x" ]; then PINS=gone
                else cat "$fp_old" > "$PINS_AT"; fp_same || PINS_OLD=$fp_old; fi
            fi
        fi
        [ -n "$PINS_OLD" ] || rm -f "$fp_old"
    } 2>/dev/null
}
# Whatever starts programs here, as text: service files, jobs, what is running.
started_here() {
    for sh_f in /etc/systemd/system/*.service /usr/lib/systemd/system/telepy*.service /lib/systemd/system/telepy*.service \
        "$HOME"/.config/systemd/user/*.service /Library/LaunchDaemons/*.plist "$HOME"/Library/LaunchAgents/*.plist \
        /etc/init.d/* /etc/rc.local; do [ ! -f "$sh_f" ] || [ ! -r "$sh_f" ] || cat "$sh_f"; done
    crontab -l </dev/null
    if [ -r /proc/self/cmdline ]; then cat /proc/[0-9]*/cmdline | tr '\000' '\n'
    else ps -axww -o args=; fi
} 2>/dev/null

uninstall() {
    unset GREP_OPTIONS 2>/dev/null || true
    # A reader that stops reading (| head) must not end this half way, and neither must the terminal going away
    # (run from Telepy's own terminal, the session ends with the tunnel): what is left to do matters more.
    trap '' PIPE HUP
    AK_LINE=$(values AUTHORIZED_KEYS_LINE | head -n 1)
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
            # With the list that kept these files through a firmware upgrade.
            as_root rm -f "$SERVICE_FILE" "/lib/upgrade/keep.d/$SERVICE_NAME" ;;
        loop)
            if command -v crontab >/dev/null 2>&1 && crontab -l 2>/dev/null | grep -qF -- "$SELF"; then
                crontab -l 2>/dev/null | grep -vF -- "$SELF" | crontab -
            fi
            pid=$(cat "$DIR/telepy-$INSTALL_ID.pid" 2>/dev/null)
            if is_my_loop "$pid"; then
                kill "$pid" 2>/dev/null
                # It stops its client and ends: waited for, so that client is not taken for another user of the key.
                un_w=0
                while kill -0 "$pid" 2>/dev/null && [ "$un_w" -lt 5 ]; do sleep 1; un_w=$((un_w + 1)); done
            fi ;;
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
    # While the key, the pinned host keys and the carrier are still here.
    tell_telepy
    forget_pins "$CONF" "$(started_here)"
    base="$DIR/telepy-$INSTALL_ID"
    # The copy a replacement keeps, when one was cut off.
    [ ! -d "$base.before" ] || { ( cd "$base.before" && rm -f ./telepy-* ); rmdir "$base.before"; }
    rm -f "$base.known_hosts" "$base-ws.bin" "$base-ws.py" "$base.pid" "$CONF" "$SELF"
    printf 'Stopped the tunnel and removed its files.\n'
    [ -z "$PINS_FOR" ] || printf "Kept the gateway's host key in %s: %s still uses it.\n" "$PINS_AT" "${PINS_FOR# }"
    if [ "$PINS" = failed ]; then
        LEFT_UNDONE=1; printf "Could not take the gateway's host key out of %s.\n" "$PINS_AT"
        [ -z "$PINS_OLD" ] || printf "That file is not what it was: its text from before is in %s. Put it back.\n" "$PINS_OLD"
    fi
    login_key
    tunnel_key
    case "$TOLD" in
        noted|known) printf 'Telepy was told that the tunnel was removed here. It stays in its list, marked so, until you delete it there or it connects again%s.\n' "${SERVER:+ ($SERVER)}" ;;
        connected) printf 'Telepy still sees this tunnel connected (is its service still running here, or another copy of it somewhere?), so it was not marked as removed there%s.\n' "${SERVER:+ ($SERVER)}" ;;
        other) printf 'This was not the install Telepy has on record for the tunnel, so it was not marked as removed there%s.\n' "${SERVER:+ ($SERVER)}" ;;
        *) printf 'Telepy could not be told. If the tunnel is still listed there, it shows as offline: delete it there too if it is not coming back%s.\n' "${SERVER:+ ($SERVER)}" ;;
    esac
    [ "$LEFT_UNDONE" = 0 ] || exit 1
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
    uninstall)
        shift
        for a in "$@"; do
            case "$a" in
                --keys) KEYS_MODE=remove ;;
                --keep-keys) KEYS_MODE=keep ;;
                *) fail "unknown option: $a (uninstall takes --keys or --keep-keys)" 64 ;;
            esac
        done
        uninstall ;;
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
