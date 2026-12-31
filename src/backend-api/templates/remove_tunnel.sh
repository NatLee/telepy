# telepy-remove-tunnel: run by Telepy over SSH when a tunnel is deleted (Linux / macOS / other POSIX).
# Phase 1 (this script): find everything that runs THIS tunnel (matched by its key — the -i file of a
# command, the key next to a unit or compose file — or, for older scripts, its reverse port; tunnel id
# and name for the one-command install; nothing else is touched), remove its files right away and write
# the stopping part into a one-shot stop script. Telepy starts the stop script last, because stopping the tunnel also cuts the
# SSH session this runs in. Every result is a line "TELEPY|<kind>|<what>|<detail>".
# Modes: delete (the above), survey (only report what is there: nothing is changed), relabel (the tunnel's service got
# new names: remove the older ones, keep the key and everything named after the install id).
# Anything that dials another server is never touched: its -p / Port / SSH_REMOTE_PORT is not this gateway's, or (on
# this gateway's port) the host keys it pins are all known and none is this gateway's.
T_ID=${t_id}
T_PORT=${t_port}
T_NAME=${t_name}
T_KEY=${t_key}
T_MODE=${t_mode}
T_INSTALL=${t_install}
T_GW_PORT=${t_gw_port}
# This gateway's host keys (the base64 part of each, space-separated): a server's identity, whatever its port or name.
T_GW_KEYS=${t_gw_keys}
# The install id a switch replaced (relabel only): its leftover files go, named after it.
T_OLD_INSTALL=${t_old_install}
SURVEY=0
[ "$T_MODE" = survey ] && SURVEY=1
KEEP_ID=""
[ "$T_MODE" = relabel ] && KEEP_ID=$T_INSTALL
# Things of another server that use this tunnel's key (the same device key on two Telepy servers): the key stays then.
KEY_ELSEWHERE=""

out() { printf 'TELEPY|%s|%s|%s\n' "$1" "$2" "$3"; }
# A command line for a report: a proxy address may carry a password (the built-in client's --proxy user:pass@host,
# and a login may itself hold an @), and a report goes to Telepy and is stored there. Everything up to the last @ of
# such a word goes, before the line is cut to length.
no_secrets() { sed -E -e 's#(--proxy[= ])[^ ]*@#\1***@#g' -e 's#://[^ /]*:[^ /]*@#://***@#g'; }
# (BSD grep still obeys it, and an option like -m1 would cut short what is read and what is kept.)
unset GREP_OPTIONS 2>/dev/null || true
# Nothing here reads input: a program that asks something (a prompt, `cat -`) gets end-of-file at once instead of
# waiting until Telepy gives up on the whole script.
exec </dev/null
# Which part the script is looking at now: when the device takes too long, Telepy says where it stopped.
# (With the device's own clock where there is one to read without starting a program: Telepy logs what took long.)
step() {
    st_at=""
    [ ! -r /proc/uptime ] || IFS=' ' read -r st_at st_idle < /proc/uptime
    out step "$1" "$st_at"
}
# Run a command for at most $1 seconds (macOS has no `timeout`): for programs that wait on something outside this
# script — a container engine that is starting or asleep, sudo, crontab, a key file. The command keeps its output; a
# watcher ends it when the time is up (then the status is 143, or 137 when it had to be killed).
lim() {
    lim_s=$1
    shift
    "$@" </dev/null &
    lim_p=$!
    # The watcher ends quietly when told to (no "Terminated" notice, no sleep left behind).
    (
        sleep "$lim_s" &
        lim_z=$!
        trap 'kill "$lim_z" 2>/dev/null; exit 0' TERM
        wait "$lim_z"
        kill "$lim_p" 2>/dev/null
        sleep 2
        kill -9 "$lim_p" 2>/dev/null
    ) </dev/null >/dev/null 2>&1 &
    lim_w=$!
    wait "$lim_p"
    lim_rc=$?
    kill "$lim_w" 2>/dev/null
    wait "$lim_w" 2>/dev/null
    return "$lim_rc"
}
# The forward as files write it (a unit, a plist line, a script): older scripts carry the number.
PORT_RE="(^|[^0-9])$T_PORT:(localhost|127\.0\.0\.1|\[::1\]|::1):[0-9]+"
# -R's value as a forward: [bind:]port:…; a port that is a variable set somewhere else needs the host and port after it
# ("$NAS:/srv" is rsync's).
FWD_ANY_RE='^(\[[^]]*\]:|[^:]*:)?([0-9]+:|\$[{]?[A-Za-z0-9_]+[}]?:[^:/]+:[$0-9])'
# A line worth reading for a forward at all (the facts below decide): a short option cluster with R, or --forward.
FWD_HINT="(-[A-Za-z0-9]*R|--forward)"

# Expand a leading ~ or $HOME.
expand_path() {
    case "$1" in
        "~") printf '%s' "$HOME" ;;
        "~/"*) printf '%s%s' "$HOME" "${1#\~}" ;;
        '$HOME'|'$HOME/'*) printf '%s%s' "$HOME" "${1#\$HOME}" ;;
        '${HOME}'*) printf '%s%s' "$HOME" "${1#\$\{HOME\}}" ;;
        *) printf '%s' "$1" ;;
    esac
}
# Is this private key the tunnel's: the .pub next to it first, else ssh-keygen derives the public key.
# (No locals in sh: names here must not clash with callers' loop variables.)
# Files the login account cannot read (a root-run unit's key in /root, another account's loop) are read with
# sudo -n when the account has it; nothing is ever changed this way.
rd() { cat "$1" 2>/dev/null || { [ -n "$SUDO" ] && $SUDO cat "$1" 2>/dev/null; }; }
# The text of all these files, one after the other (those this account can read in one go).
rd_all() {
    ra_left=$#
    while [ "$ra_left" -gt 0 ]; do
        ra_f=$1
        shift
        ra_left=$((ra_left - 1))
        [ -f "$ra_f" ] || continue
        if [ -r "$ra_f" ]; then set -- "$@" "$ra_f"; else rd "$ra_f"; fi
    done
    [ $# -eq 0 ] || cat -- "$@" 2>/dev/null
}
exists() { [ -f "$1" ] || { [ -n "$SUDO" ] && $SUDO test -f "$1" 2>/dev/null; }; }
km_check() {
    exists "$1" || return 1
    if rd "$1.pub" | awk '{print $2}' | grep -qxF -- "$T_KEY"; then return 0; fi
    command -v ssh-keygen >/dev/null 2>&1 || return 1
    lim 10 ssh-keygen -y -P '' -f "$1" 2>/dev/null | awk '{print $2}' | grep -qxF -- "$T_KEY" && return 0
    [ -n "$SUDO" ] && lim 10 $SUDO ssh-keygen -y -P '' -f "$1" 2>/dev/null | awk '{print $2}' | grep -qxF -- "$T_KEY"
}
# Lists of paths (here and below) hold one a line, each between newlines: a path may have a space in it.
NL='
'
# To walk one: `lines_on; for x in $LIST; do lines_off; …; done; lines_off`: no split at blanks, no glob.
BLANKS=$IFS
lines_on() { set -f; IFS=$NL; }
lines_off() { set +f; IFS=$BLANKS; }
# Answers are remembered per path (so sudo is asked once per key file, not once per line).
KM_YES=$NL
KM_NO=$NL
key_matches() {
    km_file=$(expand_path "$1")
    case "$KM_YES" in *"$NL$km_file$NL"*) return 0 ;; esac
    case "$KM_NO" in *"$NL$km_file$NL"*) return 1 ;; esac
    if km_check "$km_file"; then KM_YES="$KM_YES$km_file$NL"; return 0; fi
    KM_NO="$KM_NO$km_file$NL"
    return 1
}
# @@telepy_ssh_words@@
# @@telepy_forget_pins@@
# Key files a text (file contents or a command line) refers to (the identity facts: -i, IdentityFile, --identity,
# KEY_FILE=, a mount at /id_rsa), one a line. -i only as ssh's option: a path like ~/.ssh/telepy-id4tzeb5.known_hosts
# names no key, and taking it for one hid a command that uses the default keys.
# Each once: a script may say `cp -i "$a"` ten thousand times.
key_paths() { facts_of identity "$(ssh_facts "$1")" | sort -u | globbed "$HOME"; }
# Paths on stdin, one a line, with a glob expanded as the shell that ran the command did (-i ~/.ssh/telepy_*; $1 = the
# home of whoever ran it). A path that is there as it is written is itself.
globbed() {
    while IFS= read -r gl_p; do
        case "$gl_p" in
            *[*?[]*)
                gl_p=$(HOME=$1; expand_path "$gl_p")
                if [ -e "$gl_p" ]; then printf '%s\n' "$gl_p"; else (IFS=; for gl_f in $gl_p; do printf '%s\n' "$gl_f"; done); fi ;;
            *) printf '%s\n' "$gl_p" ;;
        esac
    done
}
# Does this text use the tunnel's key?
uses_key() {
    while IFS= read -r uk_path; do
        [ -n "$uk_path" ] && key_matches "$uk_path" </dev/null && return 0
    done <<TELEPY_KEY_PATHS
$(key_paths "$1")
TELEPY_KEY_PATHS
    return 1
}
# The new service of a rename (named after the install id): never touched in relabel mode. Its login is
# `<gateway user>-<id>@host` whatever the gateway user is called, which is all a plain dbclient line has of the id.
kept_new() {
    [ -n "$KEEP_ID" ] || return 1
    case "$1" in *"telepy-$KEEP_ID"*|*"telepy-docker-compose-$KEEP_ID"*|*"tunnel.$KEEP_ID"*|*"-$KEEP_ID@"*|*"-$KEEP_ID."*@*) return 0 ;; esac
    return 1
}
# Ports a text dials (-p, Port, SSH_REMOTE_PORT, the carrier's --server / --tcp host:N). Nothing = it does not say.
dial_ports() {
    dp_facts=$(ssh_facts "$1")
    dp_ports=$(facts_of port "$dp_facts"; facts_of server "$dp_facts" | sed -n 's/^.*:\([0-9][0-9]*\)$/\1/p')
    # One inside a ProxyCommand counts only when nothing else names any.
    [ -n "$dp_ports" ] || dp_ports=$(facts_of proxy_port "$dp_facts")
    [ -z "$dp_ports" ] || printf '%s\n' "$dp_ports"
}
# Its -R forwards: one of this tunnel's number (older scripts), or any at all (new scripts ask for 0, so the number
# cannot tell; the key does) including the built-in client's --forward. Never a -L with the same number.
fwd_mine() { facts_of forward "$(ssh_facts "$1")" | grep -Eq -- "^(\[[^]]*\]:|[^:]*:)?$T_PORT:(localhost|127\.0\.0\.1|\[::1\]|::1):[0-9]+"; }
fwd_any() {
    fa_facts=$(ssh_facts "$1")
    [ -n "$(facts_of carrier_forward "$fa_facts")" ] && return 0
    facts_of forward "$fa_facts" | grep -Eq -- "$FWD_ANY_RE"
}
# --- which server a text dials -------------------------------------------------------------------------
# The port decides first, as it always did: a text that names ports, none of them this gateway's, is another server's.
# The host keys it pins can only ADD to that, never take it away: on this gateway's port, a text whose pinned keys are
# all known and none is this gateway's is another server's too (two Telepy servers on the default port, one device key).
# Anything that cannot be read with certainty (a path with a token this script does not expand, a file it may not
# read, a certificate authority) is no evidence, and the port alone decides, as before.
#
# A known_hosts path as the account ($2 = its home) would open it: ~, $HOME, %d; a shell variable the same text
# assigns (the connection scripts write KNOWN_HOSTS="$HOME/.ssh/..." first); a relative path from the folder of the
# file that names it ($4: a compose file mounts ./telepy_known_hosts). Fails when something is left unexpanded.
kh_resolve() {
    kr_path=$1
    case "$kr_path" in
        '$'[A-Za-z_]*|'${'[A-Za-z_]*)
            kr_var=$(printf '%s' "$kr_path" | sed -E 's/^\$\{?([A-Za-z_][A-Za-z0-9_]*)\}?.*$/\1/')
            case "$kr_var" in
                HOME) ;;
                *)
                    kr_rest=$(printf '%s' "$kr_path" | sed -E 's/^\$\{?[A-Za-z_][A-Za-z0-9_]*\}?//')
                    kr_val=$(printf '%s\n' "$3" | sed -n -E "s/^[[:space:]]*(export[[:space:]]+)?$kr_var=[\"']?([^\"']*)[\"']?[[:space:]]*\$/\\2/p" | head -n 1)
                    [ -n "$kr_val" ] || return 1
                    kr_path=$kr_val$kr_rest ;;
            esac ;;
    esac
    # In a systemd unit, %h is the home of the account the unit runs as (systemd expands it before ssh sees it).
    case "$4" in */systemd/*) case "$kr_path" in '%h'|'%h/'*) kr_path=$2${kr_path#%h} ;; esac ;; esac
    case "$kr_path" in
        "~") kr_path=$2 ;;
        "~/"*) kr_path=$2${kr_path#\~} ;;
        '$HOME'|'$HOME/'*) kr_path=$2${kr_path#\$HOME} ;;
        '${HOME}'*) kr_path=$2${kr_path#\$\{HOME\}} ;;
        '%d'|'%d/'*) kr_path=$2${kr_path#%d} ;;
    esac
    # ssh expands ~ only at the start (com~apple~CloudDocs in an iCloud Drive path is a name).
    case "$kr_path" in *'$'*|*'%'*|'~'*|"") return 1 ;; esac
    case "$kr_path" in
        /*) ;;
        *) [ -n "$4" ] || return 1; kr_path=$4/${kr_path#./} ;;
    esac
    printf '%s' "$kr_path"
}
# The key of every known_hosts line of stdin that applies to the alias $1 (no alias: every line). A line is
# [marker] [hosts] <key type> <key>: the hosts may be missing (the built-in client takes a bare key), the key type is
# one ssh really has and the key starts the way every SSH public key does, so ordinary text (`if ssh-add -l`,
# `After=ssh-agent.service …`) is never taken for a pinned key. Comments and @revoked lines never apply; a hashed or
# wildcard host may, so it counts. A @cert-authority line prints "CA": a server could then show a certificate, which
# this script cannot judge.
# $2 = exact: only a line whose host is the alias itself counts, and a hashed or wildcard host prints "CA" (it cannot
# be told whether it is that host). For text that is not a file of pinned hosts: a script that carries its own
# known_hosts lines also carries other keys (an authorized_keys line it appends), and the account's own known_hosts
# holds every host it ever met.
kh_keys() {
    tr -d '\r' | awk -v alias="$1" -v exact="$2" '
        function is_type(w) { return w ~ /^(ssh-rsa|ssh-dss|ssh-ed25519|ecdsa-sha2-nistp256|ecdsa-sha2-nistp384|ecdsa-sha2-nistp521|sk-ssh-ed25519@openssh\.com|sk-ecdsa-sha2-nistp256@openssh\.com)$/ }
        function is_key(w) { return w ~ /^AAAA[A-Za-z0-9+\/=]+$/ }
        /^[[:space:]]*#/ || NF < 2 { next }
        {
            marker = ""; first = 1
            if ($1 ~ /^@/) { marker = $1; first = 2 }
            if (is_type($first) && is_key($(first + 1))) { host = ""; key = $(first + 1) }
            else if (NF > first && is_type($(first + 1)) && is_key($(first + 2))) { host = $first; key = $(first + 2) }
            else next
            if (marker == "@revoked") next
            if (exact != "") {
                if (host == "" || alias == "") next
                if (host ~ /^\|/ || host ~ /[*?!]/) { print "CA"; next }
            }
            if (marker == "@cert-authority") { print "CA"; next }
            if (marker != "") next
            if (alias != "" && host != "" && host !~ /^\|/ && host !~ /[*?!]/) {
                n = split(host, hosts, ","); hit = 0
                for (i = 1; i <= n; i++) if (hosts[i] == alias) hit = 1
                if (!hit) next
            }
            print key
        }'
}
# Adds the keys known_hosts file $1 pins (as $4/$2 read it, see kh_resolve) to po_keys, for pins_other. Fails when
# the file cannot be read with certainty; a file that is not there for an account that may look is no file.
pin_file() {
    pf_path=$(kh_resolve "$1" "$2" "$3" "$4") || return 1
    [ "$pf_path" = /dev/null ] && return 0
    if [ ! -e "$pf_path" ]; then
        # Not there for this account; unknown when it may only be hidden from it.
        [ -n "$SUDO" ] && $SUDO test -e "$pf_path" 2>/dev/null || { [ -r "$(dirname "$pf_path")" ] && return 0; return 1; }
    fi
    # Only a plain file is read (never a device or a pipe such as /dev/stdin: reading one would take the input
    # of whatever loop this runs in), and with no input of its own.
    [ -f "$pf_path" ] || { [ -n "$SUDO" ] && $SUDO test -f "$pf_path" 2>/dev/null; } || return 1
    pf_text=$(rd "$pf_path" </dev/null) || return 1
    po_keys="$po_keys
$(printf '%s\n' "$pf_text" | kh_keys "$po_alias")"
}
# Does this text pin host keys, all of them known, none of them this gateway's? $2 = the home of whoever runs it,
# $3 = the folder of the file the text is from (for a relative path), when there is one.
pins_other() {
    [ -n "$T_GW_KEYS" ] || return 1
    po_home=${2:-$HOME}
    po_facts=$(ssh_facts "$1")
    po_alias=$(facts_of alias "$po_facts" | head -n 1)
    # Keys in the text itself: the built-in client's --host-key, and the known_hosts lines a connection script carries.
    po_keys=$(facts_of host_key "$po_facts" | kh_keys "")
    # Lines the text carries itself (a downloaded script writes them out under the alias it then names).
    po_keys="$po_keys
$(printf '%s\n' "$1" | kh_keys "$po_alias" exact)"
    # The known_hosts files it names: ssh's, the built-in client's, a container's mount (never a glob).
    po_files=$({ facts_of known_hosts "$po_facts"; facts_of known_hosts_flag "$po_facts"; } | globbed "$po_home"; facts_of known_hosts_mount "$po_facts")
    # Dropbear's dbclient has no such option: it pins the host by name in the account's own known_hosts, and only
    # that host's own line counts there (the file holds every host the account ever met). OpenSSH without the option
    # is NOT read this way: its port may come from ~/.ssh/config and the same name may be pinned for another port.
    if [ -z "$po_files" ] && [ -n "$(facts_of dbclient "$po_facts")" ]; then
        po_host=$(facts_of dest "$po_facts" | tail -n 1 | sed 's/^.*@//')
        [ -n "$po_host" ] || return 1
        [ -f "$po_home/.ssh/known_hosts" ] || return 1
        po_text=$(rd "$po_home/.ssh/known_hosts" </dev/null) || return 1
        po_keys="$po_keys
$(printf '%s\n' "$po_text" | kh_keys "$po_host" exact)"
    fi
    while IFS= read -r po_file; do
        [ -n "$po_file" ] || continue
        pin_file "$po_file" "$po_home" "$1" "$3" || return 1
    done <<TELEPY_KH_FILES
$po_files
TELEPY_KH_FILES
    po_keys=$(printf '%s\n' "$po_keys" | grep -v '^$')
    [ -n "$po_keys" ] || return 1
    printf '%s\n' "$po_keys" | grep -qx CA && return 1
    for po_key in $T_GW_KEYS; do
        printf '%s\n' "$po_keys" | grep -qxF -- "$po_key" && return 1
    done
    return 0
}
# Goes to another server (the same key may serve two Telepy servers). $2 = the home of whoever runs the text, $3 =
# the folder of the file it is from, when there is one.
foreign() {
    if [ -n "$T_GW_PORT" ]; then
        fp_list=$(dial_ports "$1")
        if [ -n "$fp_list" ] && ! printf '%s\n' "$fp_list" | grep -qx -- "$T_GW_PORT"; then return 0; fi
    fi
    pins_other "$1" "$2" "$3"
}
# The home a PROCESS line's known_hosts paths are relative to: its owner's (the line starts with the pid). A crontab
# or rc.local line starts with a number too (the minute): its caller says whose it is instead.
line_home() {
    lh_pid=$(printf '%s' "$1" | awk '{print $1}')
    case "$lh_pid" in
        ""|*[!0-9]*) printf '%s' "$HOME" ;;
        *) owner_home "$lh_pid" ;;
    esac
}
# " (port N)" for a report line, or nothing when the text names no port (the built-in client on the web port only).
port_note() {
    pn_port=$(dial_ports "$1" | head -n 1)
    [ -n "$pn_port" ] && printf ' (port %s)' "$pn_port"
}
# A command that names no key file uses its account's default keys (what ssh tries on its own). It is this tunnel's
# when it dials this very gateway (its port is named) with a -R forward and one of those defaults is the tunnel key.
DEFAULT_KEYS="id_ed25519 id_ecdsa id_rsa id_ed25519_sk id_ecdsa_sk id_dsa"
home_of() {
    case "$1" in ""|*[!A-Za-z0-9._-]*) return 0 ;; esac
    eval "printf '%s' ~$1" 2>/dev/null
}
dials_here_with_forward() {
    [ -n "$T_GW_PORT" ] || return 1
    dial_ports "$1" | grep -qx -- "$T_GW_PORT" || return 1
    facts_of forward "$(ssh_facts "$1")" | grep -Eq -- "$FWD_ANY_RE"
}
default_key_of() {
    [ -n "$2" ] || return 1
    # (No -R at all: the two readings below have nothing to find.)
    printf '%s\n' "$1" | grep -Eq -e "${OPT_AT}R" || return 1
    [ -n "$(key_paths "$1")" ] && return 1
    dials_here_with_forward "$1" || return 1
    for dk in $DEFAULT_KEYS; do key_matches "$2/.ssh/$dk" && return 0; done
    return 1
}
# Whose default keys a unit / plist / script would use: User= / UserName, root for system ones, else this account.
file_home() {
    fh_user=$(printf '%s\n' "$2" | sed -n 's/^User=//p' | head -n 1)
    [ -n "$fh_user" ] || fh_user=$(printf '%s' "$2" | tr -d '\n' | sed -n 's:.*<key>UserName</key>[[:space:]]*<string>\([^<]*\)</string>.*:\1:p')
    case "$1" in /etc/systemd/*|/lib/systemd/*|/usr/lib/systemd/*|/Library/LaunchDaemons/*) [ -n "$fh_user" ] || fh_user=root ;; esac
    if [ -n "$fh_user" ]; then home_of "$fh_user"; else printf '%s' "$HOME"; fi
}
# A file's text as a command line: a launchd plist puts every argument in its own <string>, so join them with spaces.
# An install in the settings layout keeps none of its values in its service file: the file only starts the launcher
# (telepy-<id>.sh), which reads telepy-<id>.install next to it. So the text of such a file is completed with what
# those settings say, written as the command line they stand for; everything below (whose key, which server, which
# known_hosts) then reads it like any other. The chain is file -> launcher -> settings: never the name alone.
#
# The settings next to a launcher ($1), as one command line. Fails when there are none.
conf_line() {
    cl_conf=${1%.sh}.install
    exists "$cl_conf" || return 1
    cl_text=$(rd "$cl_conf" </dev/null) || return 1
    printf '%s\n' "$cl_text" | grep -q '^FORMAT=' || return 1
    cl_get() { printf '%s\n' "$cl_text" | sed -n "s/^$1=//p" | tail -n 1; }
    cl_id=$(cl_get INSTALL_ID); cl_key=$(cl_get KEY); cl_port=$(cl_get GATEWAY_PORT); cl_kh=$(cl_get KNOWN_HOSTS)
    cl_alias=$(cl_get HOST_KEY_ALIAS); cl_ws=$(cl_get WS_URL)
    [ -n "$cl_kh" ] || cl_kh="$(dirname "$cl_conf")/telepy-$cl_id.known_hosts"
    printf 'telepy-settings %s' "$(ssh_quote "$cl_conf")"
    [ -z "$cl_key" ] || printf ' -i %s' "$(ssh_quote "$cl_key")"
    # The gateway's port is named whatever the way in: it is part of which server this is, also on the web port only.
    printf ' -p %s' "${cl_port:-22}"
    # One file whatever the client (an ssh option would be split at a space).
    printf ' --known-hosts %s' "$(ssh_quote "$cl_kh")"
    [ -z "$cl_alias" ] || printf ' -o HostKeyAlias=%s' "$(ssh_quote "$cl_alias")"
    [ -z "$cl_ws" ] || printf ' --ws %s' "$cl_ws"
    printf ' -R 0:%s %s-%s@%s\n' "$(cl_get FORWARD)" "$(cl_get GATEWAY_USER)" "$cl_id" "$(cl_get GATEWAY_HOST)"
}
text_of() {
    # A launcher itself: its settings are its text (the launcher is the same file on every machine).
    case "$1" in */telepy-*.sh) conf_line "$1" && return 0 ;; esac
    to_text=$(rd "$1")
    printf '%s\n' "$to_text"
    for to_launcher in $(printf '%s\n' "$to_text" | grep -oE -- "$LAUNCHER_RE" | sort -u); do
        conf_line "$to_launcher"
    done
    return 0
}
# Does a file run a reverse tunnel at all: a -R with a forward (or a variable) as its value (rsync has a -R too), the
# built-in client's --forward, ssh's RemoteForward, or the tunnel image's settings.
runs_tunnel() {
    rt_facts=$(ssh_facts "$1")
    [ -n "$(facts_of carrier_forward "$rt_facts")" ] && return 0
    facts_of forward "$rt_facts" | grep -Eq -e "$FWD_ANY_RE" -e '^\$[{]?[A-Za-z0-9_]+[}]?$' && return 0
    printf '%s\n' "$1" | grep -Eqi 'RemoteForward|SSH_(TUNNEL|REMOTE)_(PORT|HOST)'
}
# No script or unit is this large: a program (what a parent process was started with), or an installer that carries its
# files (a Miniconda .sh in a home folder is over a hundred megabytes, and reading it word by word took the whole 90
# seconds the caller waits). Not read.
is_program() {
    [ -n "$(find -L "$1" -size +2048 2>/dev/null)" ] && return 0
    [ ! -r "$1" ] && [ -n "$SUDO" ] && [ -n "$($SUDO find -L "$1" -size +2048 2>/dev/null)" ]
}
# What a text must have somewhere to be this tunnel's or to use its key: this port, one of the spellings of a key
# (ssh_facts: identity), or a -R, for the account's default keys. Reading a text word by word takes a router's
# processor a second for every two kilobytes: its 66 init scripts took over three minutes, the caller waits for 90
# seconds, and nothing Telepy does on such a device after looking at it could work. A new spelling in ssh_facts is needed here too.
OPT_AT="(^|[^A-Za-z0-9_-])-[A-Za-z0-9]*"
KEY_HINT="$T_PORT:|SSH_TUNNEL_PORT|${OPT_AT}[iR]|[Ii][Dd][Ee][Nn][Tt][Ii][Tt][Yy]|KEY_FILE=|:/id_rsa"
# Of many files ($@), those has_port has to read, one a line: what it says yes to has a KEY_HINT in the file itself, or
# in the settings of a launcher the file starts (text_of). One grep reads them all; a look at each took a router's 66
# init scripts 650 processes. A file only sudo can read is one to look at, a name that is no plain file never is.
LAUNCHER_RE="/[^ '\"<>]*/telepy-[a-z0-9]+\.sh"
worth_reading() {
    wr_left=$#
    while [ "$wr_left" -gt 0 ]; do
        wr_f=$1
        shift
        wr_left=$((wr_left - 1))
        if [ ! -r "$wr_f" ]; then
            if [ -e "$wr_f" ] || [ -n "$SUDO" ]; then printf '%s\n' "$wr_f"; fi
        elif [ -f "$wr_f" ]; then set -- "$@" "$wr_f"; fi
    done
    [ $# -eq 0 ] || grep -lE -e "$KEY_HINT" -e "$LAUNCHER_RE" -- "$@" </dev/null 2>/dev/null
}
# A file of this tunnel: it carries its number (older scripts) or refers to its key, and dials this server.
has_port() {
    exists "$1" || return 1
    is_program "$1" && return 1
    kept_new "$1" && return 1
    hp_text=$(text_of "$1")
    printf '%s\n' "$hp_text" | grep -Eq -e "$KEY_HINT" || return 1
    hp_home=$(file_home "$1" "$(rd "$1")")
    if printf '%s\n' "$hp_text" | grep -Eq -- "$PORT_RE|SSH_TUNNEL_PORT[=:][\" ]*$T_PORT([^0-9]|$)" || uses_key "$hp_text" || default_key_of "$hp_text" "$hp_home"; then
        # The key alone is not enough: a script may use it to log in somewhere (a backup). It stays, and so does the key.
        if ! runs_tunnel "$hp_text"; then
            uses_key "$hp_text" && KEY_ELSEWHERE="$KEY_ELSEWHERE $1"
            return 1
        fi
        if foreign "$hp_text" "$hp_home" "$(dirname "$1")"; then
            out kept other-server "$1$(port_note "$hp_text")"
            uses_key "$hp_text" && KEY_ELSEWHERE="$KEY_ELSEWHERE $1"
            return 1
        fi
        return 0
    fi
    return 1
}
# A command line of this tunnel: -R with its number, or any -R plus its key (never a -L only client).
# A process line starts with its pid (its owner's default keys count). For a crontab or rc.local line the caller
# gives the home of the account it belongs to ($2): the files it pins its host by are read from there. Whose default
# keys such a line would use is left as it always was (read off the line's first word): a line that names no key and
# no known_hosts says too little about its server to be removed on a better guess of the account.
line_is_mine() {
    kept_new "$1" && return 1
    lm_home=$(line_home "$1")
    foreign "$1" "${2:-$lm_home}" && return 1
    fwd_mine "$1" && return 0
    fwd_any "$1" || return 1
    uses_key "$1" && return 0
    default_key_of "$1" "$lm_home"
}
# Does a crontab / rc.local line ($1, of the account whose home is $2) start one of this tunnel's runners ($RUNNERS,
# found below)? One of its words, as sh reads them (quotes, a `\ `), with a leading ~ or $HOME that account's home, is
# a runner's path; a word with blanks is a command of its own (sh -c '…'). Only the whole path: a longer one
# (`x.sh.bak`, a log `x.sh.log`, `/backup/…/x.sh`) or the unquoted `…/telepy-work ours.sh` (which runs telepy-work) is
# somebody else's file. A comment is read like any text, as line_is_mine reads it. In a line that changes the account
# (su, sudo -u …) or HOME nobody can say whose home ~ and $HOME are: only a path in full counts there. When in doubt the line
# stays: one that starts a script that is gone does nothing.
starts_runner() {
    case "$RUNNERS" in ""|"$NL") return 1 ;; esac
    sr_home=$2
    printf '%s\n' "$1" | grep -Eq '(^|[^A-Za-z0-9_.-])((su|sudo|doas|runuser)[[:blank:]]|HOME=)' && sr_home=
    lines_on
    for sr_w in $(ssh_words "$1"); do
        lines_off
        # runner=/path/x.sh; exec "$runner"
        case "$sr_w" in [A-Za-z_]*=[/~$]*) sr_w=${sr_w#*=} ;; esac
        [ -z "$sr_home" ] || sr_w=$(HOME=$sr_home; expand_path "$sr_w")
        case "$RUNNERS" in *"$NL$sr_w$NL"*) return 0 ;; esac
        case "$sr_w" in *[" 	"]*) (starts_runner "$sr_w" "$sr_home") && return 0 ;; esac
    done
    lines_off
    return 1
}
# Is it plain, without reading it word by word (some ninety processes a line), that a crontab / rc.local line is neither
# this tunnel's nor starts one of its runners? The first needs an R among the letters of an option or --forward
# (FWD_HINT, as for processes), the second a runner's own file name; quotes and backslashes may stand anywhere in
# either, so they are taken out first, and a line with a variable or a command in it is always read in full.
plain_line() {
    pl_text=$1
    case "$1" in
        *'$'*|*'`'*) return 1 ;;
        *[\\\"\']*) pl_text=$(printf '%s' "$1" | tr -d "\\\\\"'") ;;
    esac
    case "$pl_text" in *-*R*|*--forward*) return 1 ;; esac
    lines_on
    for pl_r in $RUNNERS; do
        lines_off
        pl_r=${pl_r##*/}
        case "$pl_r" in *[\\\"\']*) return 1 ;; esac
        case "$pl_text" in *"$pl_r"*) return 1 ;; esac
    done
    lines_off
    return 0
}
# The lines of a crontab / rc.local ($1, of the account whose home is $2) that stay, each as it was (read -r, printf):
# all but those that run this tunnel or start one of its runners.
keep_lines() {
    # A table with a HOME= of its own: its ~ and $HOME are not the account's home, so only full paths count.
    kl_home=$2
    printf '%s\n' "$1" | grep -Eq '^[[:blank:]]*HOME[[:blank:]]*=' && kl_home=
    printf '%s\n' "$1" | while IFS= read -r kl; do plain_line "$kl" || { ! line_is_mine "$kl" "$2" && ! starts_runner "$kl" "$kl_home"; } && printf '%s\n' "$kl"; done
}

OS=$(uname -s 2>/dev/null || echo unknown)
ME=$(id -un 2>/dev/null || echo "?")
MY_UID=$(id -u 2>/dev/null || echo 1)
SUDO=""
ROOT=0
step "sudo"
if [ "$MY_UID" = 0 ]; then
    ROOT=1
elif command -v sudo >/dev/null 2>&1 && lim 10 sudo -n true >/dev/null 2>&1; then
    SUDO="sudo -n"
    ROOT=1
fi
out platform "$OS" "$ME root=$ROOT"
if [ -z "$HOME" ] || [ ! -d "$HOME" ]; then
    out failed home "no home directory for $ME"
    exit 0
fi
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$MY_UID}"

STOP=""
if [ "$SURVEY" = 0 ]; then
    STOP=$(mktemp "${TMPDIR:-/tmp}/telepy-stop-$T_ID.XXXXXX" 2>/dev/null) || STOP="$HOME/.telepy-stop-$T_ID.sh"
    if ! printf '#!/bin/sh\n# telepy-remove-tunnel stop script for tunnel #%s (deletes itself)\nsleep 2\n' "$T_ID" > "$STOP"; then
        out failed stopscript "$STOP"
        exit 0
    fi
    chmod 700 "$STOP"
fi
STOPS=0
LATE=""
# Stopping steps go into the stop script; logs are deleted last, once their writers have stopped (LATE).
# A survey only reports.
later() { [ "$SURVEY" = 1 ] && return 0; printf '%s\n' "$1" >> "$STOP"; STOPS=$((STOPS + 1)); out scheduled "$2" "$3"; }
latelog() {
    if [ "$SURVEY" = 1 ]; then out found log "$2"; return 0; fi
    LATE="$LATE$1
"; STOPS=$((STOPS + 1)); out scheduled log "$2"
}
# known_hosts files the removed parts used (UserKnownHostsFile=…); deleted at the end when nothing else uses them.
OLD_KH=$NL
note_kh() {
    nk_facts=$(ssh_facts "$1")
    nk_files=$(facts_of known_hosts "$nk_facts"; facts_of known_hosts_flag "$nk_facts")
    # Several files are somebody's own arrangement: what Telepy writes names one.
    [ "$(printf '%s\n' "$nk_files" | sort -u | grep -c .)" -le 1 ] || return 0
    while IFS= read -r nk; do
        [ -n "$nk" ] || continue
        nk=$(expand_path "$nk")
        case "$nk" in /dev/null) continue ;; esac
        case "$(basename "$nk")" in *telepy*) ;; *) continue ;; esac
        kept_new "$nk" && continue
        case "$OLD_KH" in *"$NL$nk$NL"*) ;; *) OLD_KH="$OLD_KH$nk$NL" ;; esac
    done <<TELEPY_KH_NOTED
$nk_files
TELEPY_KH_NOTED
}
# Files the stop script deletes (left out when checking whether anything still uses known_hosts).
GOING=$NL
FOUND_JOIN=0

q() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

# Delete; fall back to sudo; else report that root is needed. A survey reports it as found.
rmf() {
    [ -e "$1" ] || [ -L "$1" ] || return 0
    if [ "$SURVEY" = 1 ]; then out found "$2" "$1"; return 0; fi
    rm -f "$1" 2>/dev/null
    if { [ -e "$1" ] || [ -L "$1" ]; } && [ -n "$SUDO" ]; then $SUDO rm -f "$1" 2>/dev/null; fi
    if [ -e "$1" ] || [ -L "$1" ]; then out needs_root "$2" "sudo rm -f $1"; else out removed "$2" "$1"; fi
}

# Where this tunnel's install keeps its files: ~/.ssh, and any folder a service file, plist, init script or crontab
# line names this install's launcher in (a join run with --ssh-dir puts everything elsewhere: a machine whose home is
# on tmpfs). Found from what starts the launcher, never guessed.
INSTALL_DIRS="$NL$HOME/.ssh$NL"
# What they say about Telepy's files, this install's and any other's.
NAMED=""
if [ -n "$T_INSTALL$T_OLD_INSTALL" ]; then
    id_re="${T_INSTALL:-$T_OLD_INSTALL}"
    [ -z "$T_INSTALL" ] || [ -z "$T_OLD_INSTALL" ] || id_re="$T_INSTALL|$T_OLD_INSTALL"
    NAMED=$( { rd_all /etc/systemd/system/*.service /usr/lib/systemd/system/telepy*.service /lib/systemd/system/telepy*.service "$HOME"/.config/systemd/user/*.service /Library/LaunchDaemons/*.plist "$HOME"/Library/LaunchAgents/*.plist /etc/init.d/* /etc/rc.local; command -v crontab >/dev/null 2>&1 && lim 10 crontab -l 2>/dev/null; } | grep -F /telepy )
    dirs=$(printf '%s\n' "$NAMED" | grep -oE "/[^ '\"<>]*/telepy-($id_re)\.sh" | sed 's#/[^/]*$##' | sort -u)
    lines_on
    for d in $dirs; do
        lines_off
        case "$INSTALL_DIRS" in *"$NL$d$NL"*) ;; *) [ -d "$d" ] && INSTALL_DIRS="$INSTALL_DIRS$d$NL" ;; esac
    done
    lines_off
fi

# --- systemd (system units: join as root, the autossh service script, units written by hand) ---------
step "systemd units"
if command -v systemctl >/dev/null 2>&1; then
    units=$(worth_reading /etc/systemd/system/*.service /lib/systemd/system/telepy*.service /usr/lib/systemd/system/telepy*.service)
    lines_on
    for f in $units; do
        lines_off
        has_port "$f" || continue
        name=$(basename "$f")
        out found systemd "$f"
        [ "$name" = "telepy-tunnel-$T_ID.service" ] && FOUND_JOIN=1
        [ -n "$T_INSTALL" ] && [ "$name" = "telepy-$T_INSTALL.service" ] && FOUND_JOIN=1
        note_kh "$(text_of "$f")"
        [ "$SURVEY" = 1 ] && continue
        if [ "$ROOT" = 1 ]; then
            logdir=$(sed -n 's/^LogsDirectory=//p' "$f" 2>/dev/null | head -n 1)
            logfiles=$(sed -n 's/.*AUTOSSH_LOGFILE=\([^" ]*\).*/\1/p' "$f" 2>/dev/null)
            $SUDO systemctl disable "$name" >/dev/null 2>&1
            rmf "$f" unit
            for w in /etc/systemd/system/*.wants/"$name"; do
                if [ -L "$w" ]; then rmf "$w" unit; fi
            done
            later "$SUDO systemctl stop $(q "$name") >/dev/null 2>&1; $SUDO systemctl daemon-reload >/dev/null 2>&1; $SUDO systemctl reset-failed $(q "$name") >/dev/null 2>&1" stop "systemd $name"
            case "$logdir" in
                telepy*) latelog "$SUDO rm -rf $(q "/var/log/$logdir")" "/var/log/$logdir" ;;
            esac
            lines_on
            for lf in $logfiles; do
                lines_off
                case "$lf" in */telepy*) latelog "$SUDO rm -f $(q "$lf")" "$lf" ;; esac
            done
            lines_off
        else
            out needs_root systemd "sudo systemctl disable --now $name && sudo rm -f $f && sudo systemctl daemon-reload"
        fi
        out note journal "journald keeps the old log lines of $name until it rotates them"
    done
    lines_off
    # systemd --user units (join without sudo).
    units=$(worth_reading "$HOME"/.config/systemd/user/*.service)
    lines_on
    for f in $units; do
        lines_off
        has_port "$f" || continue
        name=$(basename "$f")
        out found systemd-user "$f"
        [ "$name" = "telepy-tunnel-$T_ID.service" ] && FOUND_JOIN=1
        [ -n "$T_INSTALL" ] && [ "$name" = "telepy-$T_INSTALL.service" ] && FOUND_JOIN=1
        note_kh "$(text_of "$f")"
        [ "$SURVEY" = 1 ] && continue
        systemctl --user disable "$name" >/dev/null 2>&1
        rmf "$f" unit
        for w in "$HOME"/.config/systemd/user/*.wants/"$name"; do
            if [ -L "$w" ]; then rmf "$w" unit; fi
        done
        later "systemctl --user stop $(q "$name") >/dev/null 2>&1; systemctl --user daemon-reload >/dev/null 2>&1; systemctl --user reset-failed $(q "$name") >/dev/null 2>&1" stop "systemd --user $name"
    done
    lines_off
fi

# --- launchd (macOS: join as LaunchDaemon / LaunchAgent) ---------------------------------------------
step "launchd jobs"
if command -v launchctl >/dev/null 2>&1; then
    jobs=$(worth_reading /Library/LaunchDaemons/*.plist "$HOME"/Library/LaunchAgents/*.plist)
    lines_on
    for f in $jobs; do
        lines_off
        has_port "$f" || continue
        label=$(basename "$f" .plist)
        out found launchd "$f"
        [ "$label" = "com.telepy.tunnel.$T_ID" ] && FOUND_JOIN=1
        [ -n "$T_INSTALL" ] && [ "$label" = "com.telepy.tunnel.$T_INSTALL" ] && FOUND_JOIN=1
        note_kh "$(text_of "$f")"
        case "$f" in
            /Library/*)
                if [ "$ROOT" = 0 ] && [ "$SURVEY" = 0 ]; then
                    out needs_root launchd "sudo launchctl bootout system/$label; sudo rm -f $f"
                    continue
                fi
                later "$SUDO launchctl bootout system/$(q "$label") >/dev/null 2>&1 || $SUDO launchctl unload -w $(q "$f") >/dev/null 2>&1" stop "launchd $label"
                later "$SUDO rm -f $(q "$f")" file "$f" ;;
            *)
                later "launchctl bootout gui/$MY_UID/$(q "$label") >/dev/null 2>&1 || launchctl bootout user/$MY_UID/$(q "$label") >/dev/null 2>&1 || launchctl unload -w $(q "$f") >/dev/null 2>&1" stop "launchd $label"
                later "rm -f $(q "$f")" file "$f" ;;
        esac
        GOING="$GOING$f$NL"
        logfiles=$(sed -n 's:.*<string>\(/[^<]*telepy[^<]*\.log\)</string>.*:\1:p' "$f" 2>/dev/null)
        lines_on
        for lf in $logfiles; do
            lines_off
            latelog "$SUDO rm -f $(q "$lf")" "$lf"
            GOING="$GOING$lf$NL"
        done
        lines_off
    done
    lines_off
fi

# --- processes running this tunnel, and the scripts that started them ---------------------------------
# (Background loops, ssh / autossh template scripts run by hand.)
step "background loops"
RUNNERS=$NL
lines_on
for d in $INSTALL_DIRS; do
    lines_off
    for r in "$d/telepy-tunnel-$T_ID.sh" ${T_INSTALL:+"$d/telepy-$T_INSTALL.sh"} ${T_OLD_INSTALL:+"$d/telepy-$T_OLD_INSTALL.sh"}; do
        case "$RUNNERS" in *"$NL$r$NL"*) continue ;; esac
        if has_port "$r"; then
            RUNNERS="$RUNNERS$r$NL"
            FOUND_JOIN=1
        fi
    done
done
lines_off
# Other loops in ~/.ssh that run this tunnel with its key, running or not: told apart by what they do, not by name
# (a deleted tunnel's loop is left behind when a rejoin writes a new key to the same file).
for r in "$HOME"/.ssh/telepy-*.sh; do
    case "$r" in *-uninstall.sh|*-ws.sh|*-ws.bin) continue ;; esac
    case "$RUNNERS" in *"$NL$r$NL"*) continue ;; esac
    has_port "$r" && RUNNERS="$RUNNERS$r$NL"
done
PIDS=""
pinfo() {
    if [ -r "/proc/$1/cmdline" ]; then tr '\000' ' ' < "/proc/$1/cmdline" 2>/dev/null
    else ps -o args= -p "$1" 2>/dev/null; fi
}
uid_of() {
    if [ -r "/proc/$1/status" ]; then awk '/^Uid:/ { print $2; exit }' "/proc/$1/status" 2>/dev/null
    else ps -o uid= -p "$1" 2>/dev/null | tr -d ' '; fi
}
# The home of the account that runs a process (this account's own from the login's HOME).
owner_home() {
    oh_uid=$(uid_of "$1")
    if [ -n "$oh_uid" ] && [ "$oh_uid" = "$MY_UID" ]; then printf '%s' "$HOME"; return 0; fi
    oh_name=""
    if [ -n "$oh_uid" ] && command -v getent >/dev/null 2>&1; then oh_name=$(getent passwd "$oh_uid" 2>/dev/null | cut -d: -f1); fi
    [ -n "$oh_name" ] || oh_name=$(ps -o user= -p "$1" 2>/dev/null | tr -d ' ')
    home_of "$oh_name"
}
# Who runs a process, and their home (this account's own come from the login: HOME / LOGNAME).
owner_of() {
    oo_uid=$(uid_of "$1")
    oo_name="" oo_home=""
    if [ -n "$oo_uid" ] && [ "$oo_uid" = "$MY_UID" ]; then
        oo_name=${LOGNAME:-$ME}
        oo_home=$HOME
    else
        if [ -n "$oo_uid" ] && command -v getent >/dev/null 2>&1; then oo_name=$(getent passwd "$oo_uid" 2>/dev/null | cut -d: -f1); fi
        [ -n "$oo_name" ] || oo_name=$(ps -o user= -p "$1" 2>/dev/null | tr -d ' ')
        case "$oo_name" in ""|*[!A-Za-z0-9._-]*) return 0 ;; esac
        oo_home=$(eval "printf '%s' ~$oo_name" 2>/dev/null)
    fi
    out found owner "$1 $oo_name $oo_home"
}
# Someone else's process: without root / sudo we cannot kill it, so report it as it is.
check_owner() {
    owner=$(uid_of "$1")
    if [ -n "$owner" ] && [ "$owner" != "$MY_UID" ] && [ "$ROOT" = 0 ]; then out needs_root process "sudo kill $1"; fi
}
ppid_of() {
    if [ -r "/proc/$1/stat" ]; then sed 's/^.*) [A-Za-z] \([0-9]*\).*/\1/' "/proc/$1/stat" 2>/dev/null
    else ps -o ppid= -p "$1" 2>/dev/null | tr -d ' '; fi
}
# A client in this install's own container shows up here as well (a Linux host sees its containers' processes). It is the
# container's, found and removed as one below: killed as a process, Docker would only start it again. A device that is
# itself a container sees its own id on every process, which is not another container.
in_container() {
    ic_id=$(grep -Eo '[0-9a-f]{64}' "/proc/$1/cgroup" 2>/dev/null | head -n 1)
    [ -n "$ic_id" ] && ! grep -q "$ic_id" /proc/self/cgroup 2>/dev/null
}
step "running processes"
if [ -r /proc/1/cmdline ]; then
    # What is asked of these lines below is about an ssh, a telepy or a shell. The shell's own read tells whether a
    # process is one (it leaves the zero bytes between the arguments out), so only those cost a process to read; one
    # whose read stops at a zero byte (an old bash) reads them all, as before.
    skips_zero=$(printf 'a\000sh\n' | { IFS= read -r z; printf '%s' "$z"; })
    ALL=$(for d in /proc/[0-9]*; do
        if [ "$skips_zero" = ash ]; then
            seen=""
            while IFS= read -r z || [ -n "$z" ]; do seen="$seen$z"; done < "$d/cmdline"
            # (With the opening bracket: bash 3.2 loses count of one in a case inside $( ).)
            case "$seen" in (*sh*|*telepy*) ;; (*) continue ;; esac
        fi
        printf '%s %s\n' "${d#/proc/}" "$(tr '\000' ' ' < "$d/cmdline")"
    done 2>/dev/null)
else
    ALL=$(ps -A -o pid= -o args= 2>/dev/null)
fi
MATCHED=$(printf '%s\n' "$ALL" | grep -E -- "$FWD_HINT" | grep -E 'ssh|telepy' | grep -v 'telepy-remove-tunnel' | grep -v 'telepy-stop-' | while IFS= read -r l; do line_is_mine "$l" && printf '%s\n' "$l"; done)
# A running tunnel to another server with this key: keep the key (and that tunnel).
ELSEWHERE=$(printf '%s\n' "$ALL" | grep -E -- "$FWD_HINT" | grep -E 'ssh|telepy' | grep -v 'telepy-remove-tunnel' | grep -v 'telepy-stop-' | while IFS= read -r l; do fwd_any "$l" || continue; else_home=$(line_home "$l"); foreign "$l" "$else_home" && { uses_key "$l" || default_key_of "$l" "$else_home"; } && printf '%s\n' "$l"; done)
if [ -n "$ELSEWHERE" ]; then
    KEY_ELSEWHERE="$KEY_ELSEWHERE (a running ssh)"
    printf '%s\n' "$ELSEWHERE" | while IFS= read -r l; do
        [ -n "$l" ] && out kept other-server "$(printf '%s' "$l" | no_secrets | cut -c1-400)$(port_note "$l")"
    done
fi
while IFS= read -r line; do
    pid=$(printf '%s' "$line" | awk '{print $1}')
    case "$pid" in ""|*[!0-9]*) continue ;; esac
    if [ -n "$T_INSTALL" ]; then
        case "$line" in *"/telepy-$T_INSTALL-ws.bin tunnel "*) in_container "$pid" && continue ;; esac
    fi
    out found process "$(printf '%s' "$line" | no_secrets)"
    owner_of "$pid"
    note_kh "$line"
    [ "$SURVEY" = 1 ] || check_owner "$pid"
    PIDS="$PIDS $pid"
    pp=$(ppid_of "$pid")
    hops=0
    while [ -n "$pp" ] && [ "$pp" != 1 ] && [ "$pp" != 0 ] && [ "$hops" -lt 3 ]; do
        script=$(pinfo "$pp" | awk '{ for (i = 2; i <= NF; i++) if ($i ~ /^\// || $i ~ /\.(sh|bash)$/) { print $i; exit } }')
        case "$script" in
            "") ;;
            /*) ;;
            *) [ -d "/proc/$pp/cwd" ] && script="$(readlink "/proc/$pp/cwd" 2>/dev/null)/$script" ;;
        esac
        if [ -n "$script" ] && has_port "$script"; then
            [ "$SURVEY" = 1 ] || check_owner "$pp"
            PIDS="$pp$PIDS"
            PIDS=" $PIDS"
            case "$RUNNERS" in *"$NL$script$NL"*) ;; *) RUNNERS="$RUNNERS$script$NL" ;; esac
        fi
        pp=$(ppid_of "$pp")
        hops=$((hops + 1))
    done
done <<EOF
$MATCHED
EOF
# A loop between two tries has no ssh child to be found by: its shell is found by the runner it runs. Left alone it
# would go on retrying from a script that is already deleted, until the next reboot. Only a shell that RUNS the
# runner counts (`sh <runner>`, `/bin/bash <runner>`, `busybox ash <runner>`): an editor or a pager that has the file
# open is somebody's work, not the loop.
if [ "$SURVEY" = 0 ]; then
    lines_on
    for r in $RUNNERS; do
        lines_off
        printf '%s\n' "$ALL" | awk -v r="$r" '
            {
                prog = $2; sub(/^.*\//, "", prog)
                at = 3
                if (prog == "busybox") { prog = $3; at = 4 }
                if (prog !~ /^(sh|bash|dash|ash|ksh|zsh)$/) next
                while (at <= NF && $at ~ /^-/) at++
                # The runner is the rest of the line up to its arguments: its path may have a space.
                rest = $0
                for (i = 1; i < at; i++) sub(/^[ \t]*[^ \t]+/, "", rest)
                sub(/^[ \t]+/, "", rest)
                if (index(rest " ", r " ") == 1) print
            }' > "${STOP}.loops" 2>/dev/null
        while IFS= read -r line; do
            pid=$(printf '%s' "$line" | awk '{print $1}')
            case "$pid" in ""|*[!0-9]*) continue ;; esac
            kept_new "$line" && continue
            case " $PIDS " in *" $pid "*) continue ;; esac
            check_owner "$pid"
            PIDS=" $pid$PIDS"
        done < "${STOP}.loops"
        rm -f "${STOP}.loops"
    done
    lines_off
fi

# Crontab lines pointing at the runners or carrying the forward.
# Lines of a crontab / rc.local ($1, of the account whose home is $3) that start another server's tunnel with this
# tunnel's key: the key stays for them.
note_elsewhere() {
    ne_lines=$(printf '%s\n' "$1" | grep -E -- "$FWD_HINT" | while IFS= read -r l; do fwd_any "$l" || continue; foreign "$l" "$3" && ( HOME=$3; KM_YES=$NL; KM_NO=$NL; uses_key "$l" || default_key_of "$l" "$3" ) && printf '%s\n' "$l"; done)
    [ -n "$ne_lines" ] || return 0
    KEY_ELSEWHERE="$KEY_ELSEWHERE ($2)"
    printf '%s\n' "$ne_lines" | while IFS= read -r l; do out kept other-server "$(printf '%s' "$l" | cut -c1-400)$(port_note "$l")"; done
}
crontab_clean() {
    CR=$(lim 10 $1 crontab -l 2>/dev/null) || return 0
    note_elsewhere "$CR" "a crontab line of $2" "$3"
    KEEP=$(keep_lines "$CR" "$3")
    [ "$KEEP" = "$CR" ] && return 0
    printf '%s\n' "$CR" | grep -v -x -F -- "$KEEP" | while IFS= read -r l; do [ -n "$l" ] && out found cron "$l"; done
    [ "$SURVEY" = 1 ] && return 0
    if [ -z "$KEEP" ]; then printf '' | $1 crontab - 2>/dev/null; else printf '%s\n' "$KEEP" | $1 crontab - 2>/dev/null; fi
    if [ "$?" = 0 ]; then out removed cron "crontab of $2"; else out failed cron "could not rewrite the crontab of $2"; fi
}
step "crontab"
if command -v crontab >/dev/null 2>&1; then
    crontab_clean "" "$ME" "$HOME"
    [ -n "$SUDO" ] && crontab_clean "$SUDO" root "$(home_of root)"
fi
# OpenWrt (procd) init scripts and /etc/rc.local: what a router's tunnel is usually started from.
step "init.d scripts"
if [ -f /etc/rc.common ]; then
    scripts=$(worth_reading /etc/init.d/*)
    lines_on
    for f in $scripts; do
        lines_off
        has_port "$f" || continue
        name=$(basename "$f")
        out found initd "$f"
        # The one-command join's procd service is named after the install id (`/etc/init.d/telepy-<id>`).
        [ -n "$T_INSTALL" ] && [ "$name" = "telepy-$T_INSTALL" ] && FOUND_JOIN=1
        note_kh "$(text_of "$f")"
        [ "$SURVEY" = 1 ] && continue
        if [ "$ROOT" = 1 ]; then
            $SUDO "$f" disable >/dev/null 2>&1
            # With its list of files a firmware upgrade keeps (written by the join, named like the service).
            keep=""; case "$name" in telepy-*) keep=" $(q "/lib/upgrade/keep.d/$name")" ;; esac
            later "$SUDO $(q "$f") stop >/dev/null 2>&1; $SUDO rm -f $(q "$f")$keep" stop "init.d $name"
            GOING="$GOING$f$NL"
        else
            out needs_root initd "sudo $f disable; sudo $f stop; sudo rm -f $f"
        fi
    done
    lines_off
fi
step "/etc/rc.local"
if [ -f /etc/rc.local ]; then
    RL=$(rd /etc/rc.local)
    RL_HOME=$(home_of root)
    note_elsewhere "$RL" "a line of /etc/rc.local" "${RL_HOME:-/root}"
    RL_KEEP=$(keep_lines "$RL" "${RL_HOME:-/root}")
    if [ "$RL_KEEP" != "$RL" ]; then
        printf '%s\n' "$RL" | grep -v -x -F -- "$RL_KEEP" | while IFS= read -r l; do [ -n "$l" ] && out found rc.local "$l"; done
        if [ "$SURVEY" = 0 ]; then
            if [ "$ROOT" = 1 ] && printf '%s\n' "$RL_KEEP" | $SUDO tee /etc/rc.local >/dev/null; then out removed rc.local /etc/rc.local
            else out needs_root rc.local "remove the Telepy line from /etc/rc.local"; fi
        fi
    fi
fi

lines_on
for r in $RUNNERS; do
    lines_off
    # A launcher of the settings layout is a loop only when its settings say so; under a service manager it is a
    # file of that service (the unit / plist / init script is what was found as the service).
    r_kind=loop
    r_service=$(sed -n 's/^SERVICE=//p' "${r%.sh}.install" 2>/dev/null | tail -n 1)
    if [ -n "$r_service" ] && [ "$r_service" != loop ]; then r_kind=launcher; fi
    out found "$r_kind" "$r"
    note_kh "$(text_of "$r")"
    # Its log: next to it, or wherever it appends (`>> /path/x.log`).
    logs="${r%.sh}.log$NL$(rd "$r" | sed -n 's/.*>> *\([^ ]*telepy[^ ]*\.log\).*/\1/p' | tr -d "'\"")"
    [ "$SURVEY" = 1 ] || rmf "$r" file
    GOING="$GOING$r$NL"
    lines_on
    for log in $logs; do
        lines_off
        if [ -f "$log" ]; then
            case "$GOING" in *"$NL$log$NL"*) continue ;; esac
            latelog "rm -f $(q "$log")" "$log"
            GOING="$GOING$log$NL"
        fi
    done
    lines_off
done
lines_off

# Downloaded scripts of this tunnel that are not running (ssh / autossh / docker templates).
step "downloaded scripts"
# These folders can be large, synced to iCloud (files not on the disk yet) or, on macOS, behind a privacy prompt that keeps
# a read over SSH waiting until someone clicks Allow on the Mac's screen. So one time-limited pass lists them and keeps
# the files that mention ssh / the Docker port variable (grep's output goes nowhere, so a grep left waiting cannot hold
# this list open); only those are read again.
DL=$(lim 20 sh -c 'for f in "$HOME"/*.sh "$HOME"/*.yml "$HOME"/*.yaml "$HOME"/Downloads/*.sh "$HOME"/Downloads/*.yml "$HOME"/Desktop/*.sh; do
    [ -f "$f" ] && grep -qE "ssh|SSH_TUNNEL_PORT" "$f" </dev/null >/dev/null 2>&1 && printf "%s\n" "$f"
done; exit 0')
case "$?" in
    137|143) out note scripts "stopped looking for downloaded tunnel scripts in the home folder, Downloads and Desktop after 20 s (macOS asks before an SSH login reads Desktop / Downloads, or the files are in iCloud and not on the disk, or the folder is very large); a tunnel script there, if any, is left alone" ;;
esac
# Reading them has a limit too, looked at between two files: a slow device, or a folder full of scripts. So those with
# the name Telepy gives them come first.
step "the text of downloaded scripts"
# (Seconds since the start where there are some: a router sets its clock right when it finds a time server.)
now() {
    n_s=""
    if [ -r /proc/uptime ]; then IFS=' .' read -r n_s n_rest < /proc/uptime; else n_s=$(date +%s 2>/dev/null); fi
    case "$n_s" in ""|*[!0-9]*) n_s=0 ;; esac
}
now
DL_UNTIL=$((n_s + 20))
while IFS= read -r f; do
    [ -n "$f" ] || continue
    now
    if [ "$n_s" -gt "$DL_UNTIL" ]; then
        out note scripts "stopped reading the scripts in the home folder, Downloads and Desktop after 20 s (there are many, or this device is slow); a tunnel script there that was not read yet, if any, is left alone"
        break
    fi
    has_port "$f" || continue
    out found script "$f"
    [ "$SURVEY" = 1 ] || rmf "$f" file
done <<EOF
$(printf '%s\n' "$DL" | grep telepy)
$(printf '%s\n' "$DL" | grep -v telepy)
EOF

# --- Docker (docker run / docker compose templates: jnovack/autossh with SSH_TUNNEL_PORT) -----------
# A container engine that is stopped, starting or asleep (Docker Desktop, OrbStack, Colima) can keep `docker` waiting,
# so every call has a time limit, and a slow engine is reported instead of stopping the whole script.
step "Docker"
DOCKER=""
if command -v docker >/dev/null 2>&1; then
    if lim 15 docker ps -q >/dev/null 2>&1; then DOCKER="docker"
    elif [ -n "$SUDO" ] && lim 15 $SUDO docker ps -q >/dev/null 2>&1; then DOCKER="$SUDO docker"; fi
    [ -z "$DOCKER" ] && out note docker "could not list containers as $ME (not in the docker group, or the container engine did not answer within 15 s); a telepy-tunnel container, if any, is left running"
fi
# The one-command install's own container: found by the install id it carries as a label, whatever it is called now, in
# the engine its settings name (a machine may have two). OWN_DOCKER = the command that reached that engine, empty when
# none did: then nobody can say whether the container is gone.
OWN_DOCKER=$DOCKER
OWN_AT=""
OWN_IDS=$NL
if [ -n "$T_INSTALL" ] && command -v docker >/dev/null 2>&1; then
    lines_on
    for d in $INSTALL_DIRS; do
        lines_off
        [ -n "$OWN_AT" ] || OWN_AT=$(sed -n 's/^DOCKER_HOST=//p' "$d/telepy-$T_INSTALL.install" 2>/dev/null | tail -n 1)
    done
    lines_off
    case "$OWN_AT" in *[!A-Za-z0-9._/:-]*) OWN_AT="" ;; esac
    if [ -n "$OWN_AT" ]; then
        if lim 15 docker -H "$OWN_AT" ps -q >/dev/null 2>&1; then OWN_DOCKER="docker -H $OWN_AT"
        elif [ -n "$SUDO" ] && lim 15 $SUDO docker -H "$OWN_AT" ps -q >/dev/null 2>&1; then OWN_DOCKER="$SUDO docker -H $OWN_AT"
        else OWN_DOCKER=""; fi
    fi
    if [ -n "$OWN_DOCKER" ] && [ "$KEEP_ID" != "$T_INSTALL" ]; then
        own=$(lim 15 $OWN_DOCKER ps -aq --no-trunc --filter "label=telepy.install=$T_INSTALL" 2>/dev/null) || OWN_DOCKER=""
        for c in $own; do
            OWN_IDS="$OWN_IDS$c$NL"
            cname=$(lim 10 $OWN_DOCKER inspect -f '{{.Name}}' "$c" 2>/dev/null | sed 's:^/::')
            out found docker "${cname:-telepy-$T_INSTALL}"
            FOUND_JOIN=1
            later "$OWN_DOCKER rm -f $c >/dev/null 2>&1" stop "docker ${cname:-$c}"
            # A join with --ssh-dir: nothing but the container names the folder its files are in.
            d=$(lim 10 $OWN_DOCKER inspect -f '{{range .Config.Cmd}}{{println .}}{{end}}' "$c" 2>/dev/null | sed -n "s#^\(/.*\)/telepy-$T_INSTALL\.sh\$#\1#p" | head -n 1)
            case "$INSTALL_DIRS" in *"$NL$d$NL"*) ;; *) [ -z "$d" ] || [ ! -f "$d/telepy-$T_INSTALL.install" ] || INSTALL_DIRS="$INSTALL_DIRS$d$NL" ;; esac
        done
    fi
fi
if [ -n "$DOCKER" ]; then
    ids=$(lim 15 $DOCKER ps -aq --no-trunc 2>/dev/null) || out note docker "the list of containers did not arrive; a telepy-tunnel container, if any, is left running"
    for c in $ids; do
        case "$OWN_IDS" in *"$NL$c$NL"*) continue ;; esac
        # Old containers carry the number in the env; new ones mount the tunnel's key at /id_rsa.
        if ! lim 10 $DOCKER inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$c" 2>/dev/null | grep -Eq "^SSH_TUNNEL_PORT=$T_PORT$"; then
            mounted=$(lim 10 $DOCKER inspect -f '{{range .Mounts}}{{if eq .Destination "/id_rsa"}}{{.Source}}{{end}}{{end}}' "$c" 2>/dev/null)
            [ -n "$mounted" ] && key_matches "$mounted" || continue
        fi
        cname=$(lim 10 $DOCKER inspect -f '{{.Name}}' "$c" 2>/dev/null | sed 's:^/::')
        # The server it dials: its environment names the port, and the known_hosts it mounts pins the host keys.
        dk_text=$(lim 10 $DOCKER inspect -f '{{range .Config.Env}}{{printf "%q" .}}{{println}}{{end}}{{range .Mounts}}{{if eq .Destination "/known_hosts"}}{{printf "%q" .Source}}:/known_hosts{{end}}{{end}}' "$c" 2>/dev/null)
        if foreign "$dk_text" "$HOME"; then
            out kept other-server "docker $cname$(port_note "$dk_text")"
            KEY_ELSEWHERE="$KEY_ELSEWHERE (the container $cname)"
            continue
        fi
        out found docker "$cname"
        later "$DOCKER rm -f $c >/dev/null 2>&1" stop "docker $cname"
        # A compose project of this install's own (`-p telepy-<id>`) leaves its network behind; a folder's project may be
        # shared, so only ours.
        project=$(lim 10 $DOCKER inspect -f '{{index .Config.Labels "com.docker.compose.project"}}' "$c" 2>/dev/null)
        case "$project" in
            telepy-*) printf '%s' "$project" | grep -Eqx 'telepy-[a-z0-9]{8}' && latelog "$DOCKER network rm ${project}_default >/dev/null 2>&1 || true" "network ${project}_default" ;;
        esac
        compose=$(lim 10 $DOCKER inspect -f '{{index .Config.Labels "com.docker.compose.project.config_files"}}' "$c" 2>/dev/null)
        compose=$(printf '%s' "$compose" | tr ',' '\n')
        lines_on
        for cf in $compose; do
            lines_off
            if has_port "$cf"; then rmf "$cf" file; fi
        done
        lines_off
        # The host keys file a one-time compose install wrote next to its file (named after the install).
        dk_kh=$(lim 10 $DOCKER inspect -f '{{range .Mounts}}{{if eq .Destination "/known_hosts"}}{{.Source}}{{end}}{{end}}' "$c" 2>/dev/null)
        case "${dk_kh##*/}" in telepy-????????.known_hosts) [ -f "$dk_kh" ] && rmf "$dk_kh" file ;; esac
        latelog "$DOCKER image rm jnovack/autossh:latest >/dev/null 2>&1 || true" "image jnovack/autossh (only if no other container uses it)"
    done
fi

# --- stop the processes last: runner loops before ssh (else the loop starts it again) ----------------
if [ -n "$PIDS" ]; then
    later "kill$PIDS >/dev/null 2>&1 || $SUDO kill$PIDS >/dev/null 2>&1; sleep 1; kill -9$PIDS >/dev/null 2>&1; $SUDO kill -9$PIDS >/dev/null 2>&1" stop "processes$PIDS"
fi

# --- files of the one-command install ------------------------------------------------------------------
step "the one-command install's files"
SSH_DIR="$HOME/.ssh"
# A loop found only by its running process (no crontab line, a join with --service loop --ssh-dir): its launcher's
# folder is one of the install's too.
lines_on
for rn in $RUNNERS; do
    lines_off
    case "$rn" in
        */"telepy-${T_INSTALL:-/}.sh"|*/"telepy-${T_OLD_INSTALL:-/}.sh")
            rn_d=${rn%/*}
            case "$INSTALL_DIRS" in *"$NL$rn_d$NL"*) ;; *) [ -d "$rn_d" ] && INSTALL_DIRS="$INSTALL_DIRS$rn_d$NL" ;; esac ;;
    esac
done
lines_off
# All its folders are known now. Another install in one of them may use the same key for another server (the join names its
# key file the same everywhere), and one in a container has no service file, crontab line or process that would say so:
# its launcher and settings do. (Those in ~/.ssh were read with the loops above.) Read in every folder before any key goes.
lines_on
for IDIR in $INSTALL_DIRS; do
    lines_off
    [ "$IDIR" != "$SSH_DIR" ] || continue
    for r in "$IDIR"/telepy-*.sh; do
        case "$r" in *-uninstall.sh|*-ws.sh|"$IDIR/telepy-${T_INSTALL:-/}.sh"|"$IDIR/telepy-${T_OLD_INSTALL:-/}.sh") continue ;; esac
        has_port "$r" || true
    done
done
lines_off
# A rename keeps the key: the new service logs in with it.
KEY_FILES=$NL
if [ "$T_MODE" != relabel ]; then
    lines_on
    for IDIR in $INSTALL_DIRS; do
        lines_off
        # Another account's ~/.ssh (root's pass finds it through a system unit): its own pass knows what else that account
        # uses the key for, and comes next.
        k_who=$(ls -ld "$IDIR" 2>/dev/null | awk '{ print $3 }')
        if [ "$IDIR" != "$SSH_DIR" ] && [ "$k_who" != "$ME" ] && [ "$IDIR" = "$(home_of "$k_who")/.ssh" ]; then continue; fi
        for k in "$IDIR"/telepy_tunnel_*; do
            [ -f "$k" ] || continue
            KEY_FILES="$KEY_FILES$k$NL"
            # Elsewhere the key may be another account's just the same: what its crontab starts counts.
            k_who=$(ls -ld "$k" 2>/dev/null | awk '{ print $3 }')
            case "$k_who" in "$ME"|""|*[!A-Za-z0-9._-]*) continue ;; esac
            if [ "$ROOT" = 0 ] || ! command -v crontab >/dev/null 2>&1; then continue; fi
            if k_cron=$(LC_ALL=C lim 10 $SUDO crontab -u "$k_who" -l 2>&1); then note_elsewhere "$k_cron" "a crontab line of $k_who" "$(home_of "$k_who")"
            else
                # No crontab is an answer; one that could not be read is not.
                case "$k_cron" in *"no crontab"*|*"No such file"*) ;; *) KEY_ELSEWHERE="$KEY_ELSEWHERE (perhaps the crontab of $k_who, which could not be read)" ;; esac
            fi
        done
    done
    lines_off
fi
if [ "$KEY_FILES" != "$NL" ]; then
    lines_on
    for k in $KEY_FILES; do
        lines_off
        case "$k" in *.pub) continue ;; esac
        [ -f "$k.pub" ] || continue
        if awk '{print $2}' "$k.pub" 2>/dev/null | grep -qxF -- "$T_KEY"; then
            if [ -n "$KEY_ELSEWHERE" ] && [ "$SURVEY" = 0 ]; then
                out kept key "$k (something else uses it too, such as a tunnel to another server:$KEY_ELSEWHERE)"
            else
                [ -n "$KEY_ELSEWHERE" ] && out note key-shared "$k"
                rmf "$k" key
                rmf "$k.pub" key
            fi
        else
            out kept key "$k (another tunnel's key)"
        fi
    done
    lines_off
fi
for U in "$SSH_DIR/telepy-uninstall-$T_ID.sh" ${T_INSTALL:+"$SSH_DIR/telepy-$T_INSTALL-uninstall.sh"}; do
    kept_new "$U" && continue
    if [ -f "$U" ] && grep -qF "(#$T_ID)" "$U" 2>/dev/null; then
        if [ "$FOUND_JOIN" = 1 ] || grep -qF "tunnel $T_NAME (#$T_ID)" "$U" 2>/dev/null || grep -qF "tunnel $T_INSTALL (#$T_ID)" "$U" 2>/dev/null; then
            out found join "$U"
            rmf "$U" file
        fi
    fi
done
# Everything below is looked for in each folder this install keeps files in (INSTALL_DIRS).
lines_on
for IDIR in $INSTALL_DIRS; do
    lines_off
    # The SSH-over-WebSocket carrier (used by this tunnel only; a rename copied it to the new name first).
    for f in "$IDIR/telepy-ws-$T_ID.py" "$IDIR/telepy-ws-$T_ID.sh" ${T_INSTALL:+"$IDIR/telepy-$T_INSTALL-ws.py" "$IDIR/telepy-$T_INSTALL-ws.bin" "$IDIR/telepy-$T_INSTALL-ws.sh" "$IDIR/telepy-docker-compose-$T_INSTALL.yml" "$IDIR/telepy-$T_INSTALL.sh"}; do
        kept_new "$f" && continue
        [ -f "$f" ] && rmf "$f" file
    done
    # A switch replaced an earlier install id: the files that id left behind (record, uninstall script, known_hosts,
    # carrier). Its service is matched by the key like any other; these are only the bookkeeping files.
    if [ "$T_MODE" = relabel ] && [ -n "$T_OLD_INSTALL" ] && [ "$T_OLD_INSTALL" != "$T_INSTALL" ]; then
        for f in "$IDIR/telepy-$T_OLD_INSTALL.install" "$IDIR/telepy-$T_OLD_INSTALL-uninstall.sh" "$IDIR/telepy-$T_OLD_INSTALL.known_hosts" "$IDIR/telepy-$T_OLD_INSTALL-ws.py" "$IDIR/telepy-$T_OLD_INSTALL.sh" "$IDIR/telepy-$T_OLD_INSTALL.pid" "$IDIR/telepy-$T_OLD_INSTALL-ws.bin" "$IDIR/telepy-$T_OLD_INSTALL-ws.sh"; do
            [ -f "$f" ] && rmf "$f" file
        done
    fi
    # The install record the join script wrote (what it installed, where, as whom; no secrets). A survey reports it.
    # dbclient has no UserKnownHostsFile: the join pinned the gateway in the account's ~/.ssh/known_hosts and listed the
    # exact lines it added in the record (KNOWN_HOSTS_LINE=…). Only those lines go; the account's other known hosts stay.
    REC="$IDIR/telepy-$T_INSTALL.install"
    if [ -n "$T_INSTALL" ] && [ -f "$REC" ]; then
        out found record "$REC"
        # The settings layout: this file is what the service reads (the launcher next to it), not only a record.
        if grep -q '^FORMAT=' "$REC" 2>/dev/null; then out note layout "settings $T_INSTALL"; fi
        case "$(sed -n 's/^SERVICE=//p' "$REC" 2>/dev/null | tail -n 1)" in
            docker|compose)
                # Said from the settings: this account may not be able to ask Docker.
                out note container "$T_INSTALL"
                # A container nobody could ask about may still be there once its files are gone: say how to remove it.
                if [ "$SURVEY" = 0 ] && [ "$T_MODE" != relabel ] && [ -z "$OWN_DOCKER" ]; then out needs_root docker "sudo docker${OWN_AT:+ -H $OWN_AT} rm -f telepy-$T_INSTALL"; fi ;;
        esac
        if [ "$SURVEY" = 1 ] || [ "$T_MODE" = relabel ]; then
            DBKH=$(sed -n 's/^DBCLIENT_KNOWN_HOSTS=//p' "$REC" 2>/dev/null | tail -n 1)
            if [ -n "$DBKH" ] && [ -f "$DBKH" ] && grep -q '^KNOWN_HOSTS_LINE=' "$REC" 2>/dev/null; then out found known_hosts "$DBKH (lines listed in $REC)"; fi
        else
            forget_pins "$REC" "$NAMED$NL$ALL"
            [ -z "$PINS_FOR" ] || out kept known_hosts "$PINS_AT (still used by$PINS_FOR)"
            case "$PINS" in
                gone) out removed known_hosts "$PINS_AT (the lines the join added)" ;;
                failed) out failed known_hosts "$PINS_AT${PINS_OLD:+ (what was in it is in $PINS_OLD)}" ;;
            esac
        fi
        [ "$SURVEY" = 1 ] || [ "$T_MODE" = relabel ] || {
            rmf "$REC" record; rm -f "$IDIR/telepy-$T_INSTALL.pid" 2>/dev/null
            # The copy a replacement keeps, when one was cut off.
            [ ! -d "$IDIR/telepy-$T_INSTALL.before" ] || { ( cd "$IDIR/telepy-$T_INSTALL.before" && rm -f ./telepy-* ); rmdir "$IDIR/telepy-$T_INSTALL.before"; }
        }
    fi
done
lines_off
# known_hosts: the ones the removed parts used, plus (delete) the join's. Kept while anything else still uses one:
# a unit, a plist, a loop, or this computer's own ssh config (a device is often someone's laptop too).
step "known_hosts files"
KHS="$OLD_KH"
if [ "$T_MODE" = delete ]; then
    case "$KHS" in *"$NL$SSH_DIR/telepy_known_hosts$NL"*) ;; *) KHS="$KHS$SSH_DIR/telepy_known_hosts$NL" ;; esac
    lines_on
    for IDIR in $INSTALL_DIRS; do
        lines_off
        [ -n "$T_INSTALL" ] || continue
        case "$KHS" in *"$NL$IDIR/telepy-$T_INSTALL.known_hosts$NL"*) ;; *) KHS="$KHS$IDIR/telepy-$T_INSTALL.known_hosts$NL" ;; esac
    done
    lines_off
fi
lines_on
for KH in $KHS; do
    lines_off
    [ -f "$KH" ] || continue
    if [ "$SURVEY" = 1 ]; then out found known_hosts "$KH"; continue; fi
    USERS=""
    # By its name alone: the folder may be written in any way (in full, ~, $HOME, %h, ${SSH_DIR}). Too much kept is
    # better than another tunnel's pin gone.
    kh_name=${KH##*/}
    for f in /etc/systemd/system/*.service "$HOME"/.config/systemd/user/*.service /Library/LaunchDaemons/*.plist "$HOME"/Library/LaunchAgents/*.plist /etc/init.d/telepy* "$SSH_DIR"/telepy-*.sh "$SSH_DIR/config" "$SSH_DIR"/telepy/*.conf; do
        [ -f "$f" ] || continue
        case "$GOING" in *"$NL$f$NL"*) continue ;; esac
        grep -qF -- "$kh_name" "$f" 2>/dev/null && USERS="$USERS $f"
    done
    # Another install's settings, while its launcher is there.
    for f in "$SSH_DIR"/telepy-*.install; do
        [ -f "${f%.install}.sh" ] || continue
        case "$GOING" in *"$NL${f%.install}.sh$NL"*) continue ;; esac
        grep -qF -- "$kh_name" "$f" 2>/dev/null && USERS="$USERS $f"
    done
    # A line that starts a tunnel at boot (another server's stays, with the key): the file it pins its host by stays too.
    if command -v crontab >/dev/null 2>&1 && lim 10 crontab -l 2>/dev/null | grep -qF -- "$kh_name"; then USERS="$USERS (a crontab line)"; fi
    if rd /etc/rc.local 2>/dev/null | grep -qF -- "$kh_name"; then USERS="$USERS /etc/rc.local"; fi
    if [ -n "$USERS" ]; then out kept file "$KH (still used by$USERS)"; else rmf "$KH" file; fi
done
lines_off

if [ "$SURVEY" = 1 ]; then
    :
elif [ "$STOPS" -gt 0 ]; then
    printf '%s' "$LATE" >> "$STOP"
    printf 'rm -f "$0"\n' >> "$STOP"
    out stopscript sh "$STOP"
else
    rm -f "$STOP"
fi
step "end"
out done "$OS" "$ME"
