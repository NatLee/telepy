# --- telepy-install-lib ---------------------------------------------------------------------------------------
# The one place that writes a tunnel's settings file (telepy-<id>.install), its launcher (telepy-<id>.sh) and its
# service file, and that starts and removes the service. The join script and the script Telepy sends for a rename,
# a switch or an update both carry this text and call it, so the files they leave are the same.
#
# The caller sets:
#   TI_ID       the install id                         TI_DIR   where the files go (absolute)
#   TI_USER     the account the tunnel runs as         TI_HOME  its home
#   TI_SERVICE  procd | systemd | systemd-user | launchd | loop, and in the join script docker | compose (join_docker.sh)
#   TI_SUDO     "" or "sudo -n": how a system file is written when this account is not root
#   TI_RETIRE_OTHERS  1 = once the new service runs, remove any other service of this id (the join's re-run)
# then: ti_begin; ti_set KEY VALUE ...; ti_install. Results: TI_FILE, TI_NAME, TI_RUNNING, TI_BOOT, TI_KEPT, TI_AS; on a
# failure ti_install returns 1 and TI_ERROR says what failed (nothing is half-written: files are moved into place).
# Names used here start with ti_ / TI_ (sh has no locals).

# BSD grep (macOS) still honours GREP_OPTIONS from the caller's environment: -m1 would drop lines, --color=always
# would put escapes into keys. Nothing here wants one.
unset GREP_OPTIONS 2>/dev/null || true
# Nothing inherited: an undo (which never runs ti_begin) must not clean a folder some environment named.
TI_NEW=""; TI_TMP=""; TI_BROKEN=""; TI_SU_HOW=""

ti_q() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }
ti_base() { printf '%s/telepy-%s' "$TI_DIR" "$TI_ID"; }
ti_conf() { printf '%s.install' "$(ti_base)"; }
ti_launcher() { printf '%s.sh' "$(ti_base)"; }
ti_root() { [ "$(id -u 2>/dev/null)" = 0 ]; }
# Run as root when needed: directly as root, else through TI_SUDO.
ti_sys() { if ti_root; then "$@"; else $TI_SUDO "$@"; fi; }

# Start the settings afresh, in a private temporary file (the folder they go to may need sudo to write: ti_install
# puts them into place).
# Every temporary file of the settings is in a folder of their own, made exclusively (mktemp -d, else mkdir, which
# fails when the name exists): in a shared /tmp nobody can have put a file or a link under a name the installer
# then writes the settings into.
ti_begin() {
    TI_ERROR=""
    # TI_TMP names the folder only once this run has made it: the join's exit trap removes whatever it names.
    TI_TMP=$( umask 077; mktemp -d "${TMPDIR:-/tmp}/telepy-settings.XXXXXX" 2>/dev/null ) || TI_TMP=""
    if [ -z "$TI_TMP" ]; then
        ti_try="${HOME:-/tmp}/.telepy-settings.$TI_ID.$$"
        ( umask 077; mkdir "$ti_try" ) 2>/dev/null || { TI_ERROR="cannot make a private temporary folder for the settings"; return 1; }
        TI_TMP=$ti_try
    fi
    TI_NEW="$TI_TMP/settings"
    TI_BROKEN=""
    # What the file is comes first: the launcher refuses a file without these two.
    printf 'FORMAT=1\nINSTALL_ID=%s\n' "$TI_ID" > "$TI_NEW" || { ti_drop_new; TI_ERROR="cannot write a temporary file for the settings"; return 1; }
}
# A write to the settings being made failed (a full disk): the install refuses them. ti_set / ti_add still return 0
# for it, because the join calls them under set -e and would end there without a word; ti_install says what failed.
ti_broken() { [ -n "$TI_BROKEN" ] || TI_BROKEN=$1; }
# One line. An empty value writes nothing; a value that holds a newline is refused (it would become another line).
ti_add() {
    [ -n "$2" ] || return 0
    case "$2" in *"
"*) TI_ERROR="the value of $1 holds a line break"; return 1 ;; esac
    printf '%s=%s\n' "$1" "$2" >> "$TI_NEW" || ti_broken "cannot write $1 into the settings"
    return 0
}
# One value for a key: an earlier line of it goes.
ti_set() {
    # grep's 1 = no such line yet; 2 = the file could not be read, which is not "absent".
    # (Written so that set -e, under which the join calls this, does not end the script on a 1.)
    ti_st=0
    grep -q "^$1=" "$TI_NEW" 2>/dev/null || ti_st=$?
    case $ti_st in
        0)  # grep -v finds at least FORMAT: its status is a real failure.
            if grep -v "^$1=" "$TI_NEW" > "$TI_NEW.tmp" && mv -f "$TI_NEW.tmp" "$TI_NEW"; then :; else
                rm -f "$TI_NEW.tmp"
                ti_broken "cannot rewrite $1 in the settings"
            fi ;;
        1) ;;
        *) ti_broken "cannot read the settings to set $1" ;;
    esac
    ti_add "$1" "$2"
}
# The file's layout: its head line, then each group's comment line followed by the group's keys, and last the comment
# for keys it does not list. Filled in by the server from conf::KEYS (the list Conf::render uses too).
# @@telepy_key_order@@
# Put the settings in that layout, once, right before the file is written. Callers set values in whatever order
# suits them (a later ti_set moves its key to the end): the join and a rename / switch / update from Telepy then
# leave the same file. A repeated key keeps the order of its lines; the value lines before and after must be the
# same, else nothing is written.
ti_arrange() {
    ti_known=$(ti_order | sed -n '/^[A-Z_][A-Z_]*$/p' | tr '\n' '|')
    ti_known=${ti_known%|}
    rm -f "$TI_NEW.arranged"
    ti_order | {
        IFS= read -r ti_line && printf '%s\n' "$ti_line"
        ti_pending=""
        while IFS= read -r ti_line; do
            case "$ti_line" in "#"*) ti_pending=$ti_line; continue ;; esac
            ti_lines=$(grep "^$ti_line=" "$TI_NEW") || continue
            [ -z "$ti_pending" ] || printf '%s\n' "$ti_pending"
            ti_pending=""
            printf '%s\n' "$ti_lines"
        done
        # What is left is not on the list (ti_pending is now its comment, the list's last line).
        ti_lines=$(grep -v -E "^(#|\$|($ti_known)=)" "$TI_NEW") || ti_lines=""
        [ -z "$ti_lines" ] || printf '%s\n%s\n' "$ti_pending" "$ti_lines"
    } > "$TI_NEW.arranged"
    # The same value lines, byte for byte, only in another order (sed and sort, not grep: nothing a grep option
    # could change); a write that stopped half-way (a full disk) shows here too.
    # Both sides must have been read (a missing sort would make both empty, hence equal).
    ti_was=$(ti_values_of "$TI_NEW") || ti_was=""
    ti_is=$(ti_values_of "$TI_NEW.arranged") || ti_is=""
    if [ -z "$ti_known" ] || [ -z "$ti_was" ] || [ "$ti_was" != "$ti_is" ]; then
        rm -f "$TI_NEW.arranged"
        TI_ERROR="the settings could not be put in order"
        return 1
    fi
    mv -f "$TI_NEW.arranged" "$TI_NEW" || { rm -f "$TI_NEW.arranged"; TI_ERROR="the settings could not be put in order"; return 1; }
}
# Value lines sorted; fails when sed or sort does (byte-wise: a value in another encoding than the locale's is
# still just bytes).
ti_values_of() {
    LC_ALL=C sed '/^#/d; /^$/d' "$1" > "$1.values" || { rm -f "$1.values"; return 1; }
    LC_ALL=C sort "$1.values"
    ti_sorted=$?
    rm -f "$1.values"
    return "$ti_sorted"
}
# Copy the lines of these keys from an older settings file as they are (this never leaves the device, so a proxy
# address with a password in it is carried without Telepy seeing it). Keys already set are left alone.
ti_carry() {
    ti_from=$1
    shift
    [ -f "$ti_from" ] || return 0
    for ti_key in "$@"; do
        grep -q "^$ti_key=" "$TI_NEW" 2>/dev/null && continue
        grep "^$ti_key=" "$ti_from" >> "$TI_NEW" 2>/dev/null || true
    done
    return 0
}
# A value of the settings being written.
ti_get() { sed -n "s/^$1=//p" "$TI_NEW" 2>/dev/null | tail -n 1; }
# The temporary settings and their folder, once they are in place or given up.
ti_drop_new() {
    [ -z "${TI_NEW:-}" ] || rm -f "$TI_NEW" "$TI_NEW.tmp" "$TI_NEW.arranged" "$TI_NEW.values" "$TI_NEW.arranged.values" 2>/dev/null
    [ -z "${TI_TMP:-}" ] || rmdir "$TI_TMP" 2>/dev/null
    TI_NEW=""; TI_TMP=""
    return 0
}

# Write a file beside its place, then move it there: a service never reads half a file. $1 path, $2 mode, text on
# stdin. Written as this account where it may (its own home), else as root (a system file, or the home of the
# account the tunnel runs as when this login is another one with sudo).
ti_put() {
    ti_tmp="$1.telepy-new"
    ti_dir=$(dirname "$1")
    mkdir -p "$ti_dir" 2>/dev/null
    if [ -d "$ti_dir" ] && [ -w "$ti_dir" ]; then
        cat > "$ti_tmp" && chmod "$2" "$ti_tmp" && mv -f "$ti_tmp" "$1"
    else
        ti_sys mkdir -p "$ti_dir" 2>/dev/null
        ti_sys tee "$ti_tmp" >/dev/null && ti_sys chmod "$2" "$ti_tmp" && ti_sys mv -f "$ti_tmp" "$1"
    fi || { TI_ERROR="cannot write $1"; return 1; }
}

ti_write_launcher() {
    ti_put "$(ti_launcher)" 700 <<'TELEPY_LAUNCHER_TEXT'
# @@telepy_launcher@@
TELEPY_LAUNCHER_TEXT
}

# Who runs the launcher owns it and its settings (root never runs what another account can change). Needed whenever
# something may have been written as somebody else: by root, or through sudo (also by the very account that owns
# them: a carrier copied with sudo is root's).
ti_own() {
    [ "$TI_AS" = root ] && ti_owner=root || ti_owner=$TI_USER
    ti_root || [ -n "$TI_SUDO" ] || return 0
    ti_group=$(id -gn "$ti_owner" 2>/dev/null)
    for ti_f in "$(ti_conf)" "$(ti_launcher)" "$(ti_base).known_hosts" "$(ti_base)-ws.bin" "$(ti_base)-ws.py"; do
        ti_sys test -e "$ti_f" 2>/dev/null && ti_sys chown "$ti_owner${ti_group:+:$ti_group}" "$ti_f" 2>/dev/null
    done
    return 0
}

# systemd reads ExecStart with its own quoting: % doubled, a word with a space in double quotes.
ti_unit_word() {
    ti_w=$(printf '%s' "$1" | sed 's/%/%%/g')
    case "$ti_w" in *" "*) printf '"%s"' "$ti_w" ;; *) printf '%s' "$ti_w" ;; esac
}
ti_xml() { printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }

# The service file: fixed text, only the id, the account and the launcher's path in it.
ti_service_text() {
    ti_l=$(ti_launcher)
    case "$TI_SERVICE" in
        systemd)
            printf '[Unit]\nDescription=Telepy reverse tunnel %s\nAfter=network-online.target\nWants=network-online.target\nStartLimitIntervalSec=0\n\n' "$TI_ID"
            printf '[Service]\nUser=%s\nEnvironment=HOME=%s\nExecStart=/bin/sh %s\nRestart=always\nRestartSec=10\n\n' "$TI_USER" "$TI_HOME" "$(ti_unit_word "$ti_l")"
            printf '[Install]\nWantedBy=multi-user.target\n' ;;
        systemd-user)
            printf '[Unit]\nDescription=Telepy reverse tunnel %s\nStartLimitIntervalSec=0\n\n' "$TI_ID"
            printf '[Service]\nExecStart=/bin/sh %s\nRestart=always\nRestartSec=10\n\n[Install]\nWantedBy=default.target\n' "$(ti_unit_word "$ti_l")" ;;
        launchd)
            printf '<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0">\n<dict>\n'
            printf '    <key>Label</key><string>com.telepy.tunnel.%s</string>\n' "$TI_ID"
            case "$TI_FILE" in /Library/*) printf '    <key>UserName</key><string>%s</string>\n' "$(ti_xml "$TI_USER")" ;; esac
            printf '    <key>ProgramArguments</key>\n    <array>\n        <string>/bin/sh</string>\n        <string>%s</string>\n    </array>\n' "$(ti_xml "$ti_l")"
            # No StandardErrorPath: nothing Telepy installs writes a file that grows on the device.
            printf '    <key>RunAtLoad</key><true/>\n    <key>KeepAlive</key><true/>\n    <key>ThrottleInterval</key><integer>10</integer>\n</dict>\n</plist>\n' ;;
        procd)
            printf '#!/bin/sh /etc/rc.common\n# Telepy reverse tunnel %s (settings: %s)\nUSE_PROCD=1\nSTART=99\nSTOP=10\n\nstart_service() {\n    procd_open_instance\n' "$TI_ID" "$(ti_conf)"
            printf '    procd_set_param command /bin/sh %s\n' "$(ti_q "$ti_l")"
            # respawn <threshold> <timeout> <retry>: restart 10 s after every exit, forever (0).
            printf '    procd_set_param respawn 3600 10 0\n    procd_set_param stdout 1\n    procd_set_param stderr 1\n'
            printf '    procd_set_param env HOME=%s\n' "$(ti_q "$TI_HOME")"
            [ "$TI_USER" = root ] || printf '    procd_set_param user %s\n' "$(ti_q "$TI_USER")"
            printf '    procd_close_instance\n}\n' ;;
    esac
}

# Where the service file goes and what the service is called.
ti_place() {
    case "$TI_SERVICE" in
        systemd) TI_NAME="telepy-$TI_ID.service"; TI_FILE="/etc/systemd/system/$TI_NAME" ;;
        systemd-user) TI_NAME="telepy-$TI_ID.service"; TI_FILE="$TI_HOME/.config/systemd/user/$TI_NAME" ;;
        launchd)
            TI_NAME="com.telepy.tunnel.$TI_ID"
            if [ "${TI_SYSTEM:-0}" = 1 ]; then TI_FILE="/Library/LaunchDaemons/$TI_NAME.plist"; else TI_FILE="$TI_HOME/Library/LaunchAgents/$TI_NAME.plist"; fi ;;
        procd) TI_NAME="telepy-$TI_ID"; TI_FILE="/etc/init.d/$TI_NAME" ;;
        loop) TI_NAME=$(ti_launcher); TI_FILE=$TI_NAME ;;
        # A container has a name and no file of its own; compose's is next to the settings.
        docker) TI_NAME="telepy-$TI_ID"; TI_FILE="" ;;
        compose) TI_NAME="telepy-$TI_ID"; TI_FILE="$TI_DIR/telepy-docker-compose-$TI_ID.yml" ;;
        *) TI_ERROR="unknown service kind: $TI_SERVICE"; return 1 ;;
    esac
}

# OpenWrt's firmware upgrade (sysupgrade) writes a new system and brings back only the files that are listed: those of
# its own packages and what a file in /lib/upgrade/keep.d names. Without a list of ours the key, the settings and the
# service were gone after it, and the router had to be joined again. The list names itself too (the next upgrade needs
# it as well) and goes with the service. Only files that are there are named; a failure is no reason to stop.
# (TI_KEEP_DIR is only ever set by tests.)
ti_keep_file() { printf '%s/%s' "${TI_KEEP_DIR:-/lib/upgrade/keep.d}" "$TI_NAME"; }
ti_keep_list() {
    printf '# Telepy reverse tunnel %s: kept by a firmware upgrade (sysupgrade)\n' "$TI_ID"
    ti_conf_of() { ti_sys sed -n "s/^$1=//p" "$(ti_conf)" 2>/dev/null | tail -n 1; }
    ti_key=$(ti_conf_of KEY)
    printf '%s\n' "$(ti_keep_file)"
    for ti_f in "$TI_FILE" /etc/rc.d/[SK][0-9][0-9]"$TI_NAME" "$(ti_conf)" "$(ti_launcher)" "$(ti_base).known_hosts" "$(ti_base)-ws.bin" "$(ti_base)-ws.py" \
        "$ti_key" "${ti_key:+$ti_key.pub}" "$(ti_conf_of AUTHORIZED_KEYS)" "$(ti_conf_of DBCLIENT_KNOWN_HOSTS)"; do
        # sysupgrade hands the lines to find unquoted: a name with a space or a pattern in it would be another file.
        case "$ti_f" in ""|*[!A-Za-z0-9._/@+:,-]*) continue ;; esac
        if [ -e "$ti_f" ] || ti_sys test -e "$ti_f" 2>/dev/null; then printf '%s\n' "$ti_f"; fi
    done
}
# TI_KEPT: yes, no (it could not be written), or empty where there is no such thing.
ti_keep() {
    TI_KEPT=""
    [ -d "${TI_KEEP_DIR:-/lib/upgrade/keep.d}" ] || return 0
    if ti_keep_list | ti_put "$(ti_keep_file)" 644 2>/dev/null; then TI_KEPT=yes; else TI_KEPT=no; TI_ERROR=""; fi
    return 0
}

# How root runs a command as the tunnel's account. su on Linux takes the shell to use (-s); macOS's and the BSDs' hand
# every argument to the account's own shell, where -s means "read commands from standard input": from a terminal it
# waits for ever (a join on a Mac hung there), from /dev/null it ends well having run nothing. So what counts is that
# the command was run, never the exit code, and nothing here gets the terminal.
ti_find_su() {
    [ -z "$TI_SU_HOW" ] || return 0
    command -v su >/dev/null 2>&1 || return 1
    for ti_how in shell login; do
        TI_SU_HOW=$ti_how
        # What the shell's own startup files print comes first.
        case "$(ti_su 'echo telepy-su' 2>/dev/null)" in *telepy-su) return 0 ;; esac
    done
    TI_SU_HOW=""
    return 1
}
# One sh command line as that account (after ti_find_su). Its own shell may be any (fish, csh): it only starts sh,
# which is given the line through the pipe, so no other shell's quoting touches it.
ti_su() {
    case "$TI_SU_HOW" in
        shell) su "$TI_USER" -s /bin/sh -c "$1" </dev/null ;;
        *) printf '%s\n' "$1" | su "$TI_USER" -c 'exec /bin/sh' ;;
    esac
}
# The account a loop runs as: the tunnel's own. As root for another account that means going through su; without a
# usable su the loop runs as root, and then root owns its files (ti_own).
ti_loop_as() {
    TI_AS=$TI_USER
    if ti_root && [ "$TI_USER" != root ]; then
        if ti_find_su; then TI_SU=yes
        else
            # No way to become that account: the loop would have to run as root from a folder that account owns,
            # which the launcher refuses. Said now, before anything is stopped or written.
            TI_ERROR="cannot start a loop as $TI_USER from root on this machine (no usable su). Run the join as $TI_USER itself, or let the tunnel run as root."
            return 1
        fi
    else
        TI_SU=""
    fi
}
ti_crontab() { if [ -n "$TI_SU" ]; then crontab -u "$TI_USER" "$@"; else crontab "$@"; fi; }
ti_loop_start() {
    ti_l=$(ti_launcher)
    # HOME is set in front of setsid / nohup (after them it would be taken for the program to run).
    ti_env="HOME=$(ti_q "$TI_HOME")"
    ti_cmd="/bin/sh $(ti_q "$ti_l")"
    if command -v setsid >/dev/null 2>&1; then ti_bg="$ti_env setsid $ti_cmd </dev/null >/dev/null 2>&1 &"
    elif command -v nohup >/dev/null 2>&1; then ti_bg="$ti_env nohup $ti_cmd </dev/null >/dev/null 2>&1 &"
    else ti_bg="( $ti_env $ti_cmd </dev/null >/dev/null 2>&1 & )"; fi
    if [ -n "$TI_SU" ]; then ti_su "$ti_bg"; else eval "$ti_bg"; fi
    TI_BOOT=no
    if command -v crontab >/dev/null 2>&1; then
        if { ti_crontab -l 2>/dev/null | grep -vF -- "$ti_l"; printf '@reboot /bin/sh %s >/dev/null 2>&1\n' "$(ti_q "$ti_l")"; } | ti_crontab - 2>/dev/null; then
            ti_crontab -l 2>/dev/null | grep -qF -- "$ti_l" && TI_BOOT=yes
        fi
    fi
    # The loop writes its pid first thing; a slow machine gets a few seconds for that.
    TI_RUNNING=no
    for ti_try in 1 2 3 4 5; do
        sleep 1
        ti_pid=$(cat "$(ti_base).pid" 2>/dev/null)
        if ti_is_loop "$ti_pid"; then TI_RUNNING=yes; break; fi
    done
}

# Every process as "PID PPID COMMAND LINE". From /proc where there is one (every Linux: a small BusyBox ps takes no -o),
# else from ps (macOS and the BSDs, which cut the line short without -ww). 1 = neither could be read, which a caller
# must never take for "no such process".
ti_procs() {
    if [ -r /proc/self/stat ]; then
        for ti_p in /proc/[0-9]*; do
            # "pid (name) state ppid …": the name may hold blanks and brackets, so it is cut off at its last bracket.
            # (A process may end while this reads: its files are gone then, said by nobody.)
            { IFS= read -r ti_st < "$ti_p/stat"; } 2>/dev/null || continue
            ti_st=${ti_st##*) }; ti_st=${ti_st#* }
            # A kernel thread has no command line.
            ti_a=$( { tr '\000' ' ' < "$ti_p/cmdline"; } 2>/dev/null ) || continue
            [ -z "$ti_a" ] || printf '%s %s %s\n' "${ti_p#/proc/}" "${ti_st%% *}" "$ti_a"
        done
        return 0
    fi
    ps -A -ww -o pid= -o ppid= -o args= 2>/dev/null
}
# Of such lines (standard input), the pids of the shells that run the file $1 and nothing else: a loop's runner, or a
# service's launcher. Not an editor that has the file open, nor the same file run with a word after it (`try`,
# `uninstall`). BusyBox's ps puts a script's name in front: {telepy-x.sh} /bin/sh /…/telepy-x.sh.
ti_shells_of() {
    awk -v r="$1" '{ n = $0; sub(/^ *[0-9]+ +[0-9]+ +([{][^}]*[}] +)?/, "", n); sub(/ +$/, "", n); if (sub(/^([^ ]*busybox )?[^ ]*sh +/, "", n) && n == r) print $1 }'
}

# Is this pid a loop of this install (a process that runs its launcher)? A pid file outlives a power cut, and the
# number may then be anybody's. The pid comes from this install's own pid file, and the test is the launcher's own
# (is_my_loop): the two guard the same file.
ti_is_loop() {
    case "$1" in ""|*[!0-9]*) return 1 ;; esac
    if [ -r "/proc/$1/cmdline" ]; then ti_args=$(tr '\000' ' ' < "/proc/$1/cmdline" 2>/dev/null)
    else ti_args=$(ps -o args= -p "$1" 2>/dev/null); fi
    case "$ti_args" in *"telepy-$TI_ID.sh"*) return 0 ;; esac
    return 1
}
# Stop this install's service and take its service file away (the settings, launcher and carrier stay: ti_remove).
ti_stop() {
    ti_place || return 1
    ti_stop_service
}
# A command of the tunnel account's own session (its systemd --user): run as that account when this is root.
ti_as_user() {
    if ti_root && [ "$TI_USER" != root ]; then
        ti_find_su || return 1
        ti_su "XDG_RUNTIME_DIR=/run/user/$(id -u "$TI_USER" 2>/dev/null) $*" 2>/dev/null
    else "$@"; fi
}
# The same for the service that TI_SERVICE / TI_NAME / TI_FILE name: the only place that knows how each kind is
# stopped. ti_retire_others hands it an earlier run's service of another kind.
ti_stop_service() {
    case "$TI_SERVICE" in
        systemd) ti_sys systemctl disable --now "$TI_NAME" >/dev/null 2>&1; ti_sys rm -f "$TI_FILE"; ti_sys systemctl daemon-reload >/dev/null 2>&1 ;;
        systemd-user) ti_as_user systemctl --user disable --now "$TI_NAME" >/dev/null 2>&1; rm -f "$TI_FILE"; ti_as_user systemctl --user daemon-reload >/dev/null 2>&1 ;;
        launchd)
            case "$TI_FILE" in
                /Library/*) ti_sys launchctl bootout "system/$TI_NAME" >/dev/null 2>&1; ti_sys rm -f "$TI_FILE" ;;
                *)
                    ti_uid=$(id -u "$TI_USER" 2>/dev/null || id -u)
                    launchctl bootout "gui/$ti_uid/$TI_NAME" >/dev/null 2>&1 || launchctl bootout "user/$ti_uid/$TI_NAME" >/dev/null 2>&1; rm -f "$TI_FILE" ;;
            esac ;;
        procd) ti_sys "$TI_FILE" stop >/dev/null 2>&1; ti_sys "$TI_FILE" disable >/dev/null 2>&1; ti_sys rm -f "$TI_FILE" "$(ti_keep_file)" ;;
        loop)
            ti_loop_as
            ti_l=$(ti_launcher)
            if command -v crontab >/dev/null 2>&1 && ti_crontab -l 2>/dev/null | grep -qF -- "$ti_l"; then
                ti_crontab -l 2>/dev/null | grep -vF -- "$ti_l" | ti_crontab - 2>/dev/null
            fi
            ti_pid=$(cat "$(ti_base).pid" 2>/dev/null)
            if ti_is_loop "$ti_pid"; then kill "$ti_pid" 2>/dev/null || ti_sys kill "$ti_pid" 2>/dev/null; fi ;;
        docker|compose) dj_remove && rm -f "$TI_DIR/telepy-docker-compose-$TI_ID.yml" ;;
    esac
    return 0
}
# Everything this install wrote, the key excepted (it is the account's, and another server may use it).
ti_remove() {
    ti_stop
    ti_drop_new
    for ti_f in "$(ti_conf)" "$(ti_conf).telepy-new" "$(ti_launcher)" "$(ti_base).known_hosts" "$(ti_base)-ws.bin" "$(ti_base)-ws.py" "$(ti_base).pid"; do
        rm -f "$ti_f" 2>/dev/null || ti_sys rm -f "$ti_f" 2>/dev/null
    done
    return 0
}

# What the service would run, asked of the launcher before anything is started: a settings mistake stops here.
# Asked as the account that will run it (root does not run another account's launcher; without su it cannot ask).
ti_check() {
    if ti_root && [ "$TI_AS" != root ]; then
        ti_find_su || return 0
        ti_shown=$(ti_su "HOME=$(ti_q "$TI_HOME") /bin/sh $(ti_q "$(ti_launcher)") show" 2>&1) && return 0
    elif [ "$(id -un 2>/dev/null)" != "$TI_AS" ]; then
        # Another account's files (written through sudo): asked as that account, or not at all.
        [ -n "$TI_SUDO" ] && $TI_SUDO -u "$TI_AS" true >/dev/null 2>&1 || return 0
        ti_shown=$($TI_SUDO -u "$TI_AS" env HOME="$TI_HOME" /bin/sh "$(ti_launcher)" show 2>&1) && return 0
    else
        ti_shown=$(HOME=$TI_HOME /bin/sh "$(ti_launcher)" show 2>&1) && return 0
    fi
    TI_ERROR="the launcher refused the settings: $ti_shown"
    return 1
}

# An install id has one service. A re-run of the join on the device may pick another kind (sudo this time and none
# before, a loop where there was a unit), and the one before must not go on next to the new one: two clients would
# compete for the tunnel at every boot. Nothing needs to remember what was there: a service file is named after
# the id, so once the new service is started, any other service of this id that is found on the device is an
# earlier run's and goes, the way its own kind is stopped (ti_stop_service). New first, old after: when the new
# one cannot be put in place (a manager refused it, a loop whose supervisor never appeared), the old one is not touched. The join asks for this
# (TI_RETIRE_OTHERS=1); a rename / switch from Telepy does not: it has its own make-before-break (the old service goes
# only after Telepy has logged in through the new one, `finish_relabel`), and the service carrying the tunnel then
# may itself be named after the id. What this account may not remove is reported in TI_LEFT
# (the new service is in place either way, and a later run with sudo finds the rest again and removes it).
# Not known here: whether a service manager that could not be reached (another account's user session) really
# stopped its client. Its file is gone, so it does not come back after a reboot; until then the gateway lets only
# one of the two in.
ti_retire_others() {
    TI_REPLACED=""; TI_LEFT=""
    ti_keep_service=$TI_SERVICE; ti_keep_name=$TI_NAME; ti_keep_file=$TI_FILE; ti_keep_system=${TI_SYSTEM:-0}; ti_keep_as=$TI_AS; ti_keep_su=$TI_SU; ti_keep_error=$TI_ERROR
    # A container is only asked about when the settings before this run say one ran the tunnel, or may still be there (a
    # Docker that does not answer can take long); between docker and compose it was replaced already (dj_start).
    ti_kinds="systemd systemd-user launchd:1 launchd:0 procd loop"
    case "$TI_PREVIOUS:$TI_SERVICE" in *:docker|*:compose|:*) ;; *) ti_kinds="$ti_kinds $TI_PREVIOUS" ;; esac
    for ti_other in $ti_kinds; do
        TI_SERVICE=${ti_other%%:*}
        case "$ti_other" in *:*) TI_SYSTEM=${ti_other##*:} ;; esac
        ti_place || continue
        [ "$TI_FILE" != "$ti_keep_file" ] || continue
        if ! ti_found; then case "$TI_SERVICE" in docker|compose) dj_settled ;; esac; continue; fi
        ti_stop_service 2>/dev/null
        if [ "$TI_SERVICE" = loop ]; then
            for ti_try in 1 2 3 4 5; do ti_is_loop "$(cat "$(ti_base).pid" 2>/dev/null)" || break; sleep 1; done
            ti_is_loop "$(cat "$(ti_base).pid" 2>/dev/null)" || rm -f "$(ti_base).pid" 2>/dev/null
        fi
        case "$TI_SERVICE" in docker|compose) ti_found || dj_settled ;; esac
        if ti_found; then TI_LEFT="$TI_LEFT $TI_SERVICE (${TI_FILE:-$TI_NAME})"; else TI_REPLACED="$TI_REPLACED $TI_SERVICE"; fi
    done
    TI_SERVICE=$ti_keep_service; TI_NAME=$ti_keep_name; TI_FILE=$ti_keep_file; TI_SYSTEM=$ti_keep_system; TI_AS=$ti_keep_as; TI_SU=$ti_keep_su; TI_ERROR=$ti_keep_error
    TI_REPLACED=${TI_REPLACED# }; TI_LEFT=${TI_LEFT# }
    return 0
}
# Is the service that TI_SERVICE / TI_FILE name on this device? A loop has no file of its own (the launcher is
# every kind's): it is there when it runs, or when cron would start it.
ti_found() {
    if [ "$TI_SERVICE" = loop ]; then
        ti_is_loop "$(cat "$(ti_base).pid" 2>/dev/null)" && return 0
        ti_loop_as 2>/dev/null
        command -v crontab >/dev/null 2>&1 && ti_crontab -l 2>/dev/null | grep -qF -- "$(ti_launcher)"
        return
    fi
    case "$TI_SERVICE" in docker|compose) dj_found; return ;; esac
    [ -e "$TI_FILE" ] || ti_sys test -e "$TI_FILE" 2>/dev/null
}
# What the caller must do at the very last moment before the service starts: called once every file, the service file
# included, is written and checked. The join notes there which processes are an earlier loop's (after the start, the
# new service's own shell runs a file of the same name) and refuses when it may not stop them. Nothing is stopped
# here: what ran before goes only once the new service is in place (ti_in_place), so a start that fails leaves it.
ti_last_moment() {
    if [ -n "${TI_BEFORE_START:-}" ]; then "$TI_BEFORE_START" || return 1; fi
    return 0
}

# Settings into place, launcher, service file, start. The settings must be complete before the service starts.
# A caller may run under `set -e` (the join script does). Much in here is allowed to fail (a job that is not loaded
# yet, a file that is not there) and every real failure is reported through TI_ERROR, so errexit is put aside for
# the duration: with it on, the script once ended without a word at the first grep that found nothing.
ti_install() {
    case $- in *e*) ti_errexit=1; set +e ;; *) ti_errexit=0 ;; esac
    ti_install_steps
    ti_result=$?
    # Whatever happened, the temporary settings go (a check that failed early returned before its own cleanup).
    ti_drop_new
    [ "$ti_errexit" != 1 ] || set -e
    return "$ti_result"
}
ti_install_steps() {
    TI_RUNNING=unknown; TI_BOOT=unknown; TI_AS=$TI_USER; TI_SU=""; TI_REPLACED=""; TI_LEFT=""; TI_PREVIOUS=""; TI_KEPT=""
    ti_place || return 1
    if [ "$TI_SERVICE" = loop ]; then ti_loop_as || return 1; fi
    ti_set SERVICE "$TI_SERVICE" && ti_set SERVICE_NAME "$TI_NAME" && ti_set SERVICE_FILE "$TI_FILE" && ti_set RUN_USER "$TI_AS" || return 1
    [ -z "$TI_BROKEN" ] || { TI_ERROR=$TI_BROKEN; return 1; }
    grep -q '^FORMAT=' "$TI_NEW" && grep -q "^INSTALL_ID=$TI_ID\$" "$TI_NEW" || { TI_ERROR="the settings were not started with ti_begin"; return 1; }
    for ti_key in CLIENT CLIENT_BIN GATEWAY_USER GATEWAY_HOST FORWARD; do
        [ -n "$(ti_get "$ti_key")" ] || { TI_ERROR="the settings have no $ti_key"; return 1; }
    done
    ti_arrange || return 1
    # The container kind before this run, if any (docker, when only the engine is still named: dj_settled).
    TI_PREVIOUS=$(sed -n 's/^SERVICE=//p' "$(ti_conf)" 2>/dev/null | tail -n 1)
    case "$TI_PREVIOUS" in docker|compose) ;; *) TI_PREVIOUS=""; if grep -q '^DOCKER_HOST=' "$(ti_conf)" 2>/dev/null; then TI_PREVIOUS=docker; fi ;; esac
    ti_write_launcher || return 1
    ti_put "$(ti_conf)" 600 < "$TI_NEW" || return 1
    ti_drop_new
    ti_own
    ti_check || return 1
    case "$TI_SERVICE" in
        systemd)
            ti_service_text | ti_put "$TI_FILE" 644 || { TI_ERROR="cannot write $TI_FILE"; return 1; }
            ti_last_moment || return 1
            ti_sys systemctl daemon-reload
            ti_sys systemctl enable "$TI_NAME" >/dev/null 2>&1 || { TI_ERROR="systemctl enable $TI_NAME failed"; return 1; }
            ti_sys systemctl restart "$TI_NAME" || { TI_ERROR="systemctl restart $TI_NAME failed (journalctl -u $TI_NAME)"; return 1; }
            sleep 1
            if ti_sys systemctl is-active --quiet "$TI_NAME"; then TI_RUNNING=yes; else TI_RUNNING=no; fi
            if ti_sys systemctl is-enabled --quiet "$TI_NAME" 2>/dev/null; then TI_BOOT=yes; else TI_BOOT=no; fi ;;
        systemd-user)
            ti_service_text | ti_put "$TI_FILE" 644 || { TI_ERROR="cannot write $TI_FILE"; return 1; }
            ti_last_moment || return 1
            systemctl --user daemon-reload
            systemctl --user enable "$TI_NAME" >/dev/null 2>&1 || { TI_ERROR="systemctl --user enable $TI_NAME failed"; return 1; }
            systemctl --user restart "$TI_NAME" || { TI_ERROR="systemctl --user restart $TI_NAME failed (journalctl --user -u $TI_NAME)"; return 1; }
            sleep 1
            if systemctl --user is-active --quiet "$TI_NAME"; then TI_RUNNING=yes; else TI_RUNNING=no; fi
            if systemctl --user is-enabled --quiet "$TI_NAME" 2>/dev/null; then TI_BOOT=yes; else TI_BOOT=no; fi ;;
        launchd)
            ti_service_text | ti_put "$TI_FILE" 644 || { TI_ERROR="cannot write $TI_FILE"; return 1; }
            ti_last_moment || return 1
            case "$TI_FILE" in
                /Library/*)
                    TI_DOMAIN=system
                    ti_sys chown root:wheel "$TI_FILE" 2>/dev/null
                    ti_sys launchctl bootout "system/$TI_NAME" >/dev/null 2>&1
                    ti_sys launchctl bootstrap system "$TI_FILE" >/dev/null 2>&1 || { TI_ERROR="launchctl could not load $TI_FILE"; return 1; } ;;
                *)
                    TI_DOMAIN="gui/$(id -u)"
                    launchctl print "$TI_DOMAIN" >/dev/null 2>&1 || TI_DOMAIN="user/$(id -u)"
                    launchctl bootout "$TI_DOMAIN/$TI_NAME" >/dev/null 2>&1
                    launchctl bootstrap "$TI_DOMAIN" "$TI_FILE" >/dev/null 2>&1 || launchctl load -w "$TI_FILE" >/dev/null 2>&1 || { TI_ERROR="launchctl could not load $TI_FILE"; return 1; } ;;
            esac
            sleep 1
            if ti_sys launchctl print "$TI_DOMAIN/$TI_NAME" 2>/dev/null | grep -q 'state = running'; then TI_RUNNING=yes; else TI_RUNNING=unknown; fi
            TI_BOOT=yes ;;
        procd)
            ti_service_text | ti_put "$TI_FILE" 755 || { TI_ERROR="cannot write $TI_FILE"; return 1; }
            ti_last_moment || return 1
            ti_sys "$TI_FILE" enable >/dev/null 2>&1 || { TI_ERROR="$TI_FILE enable failed"; return 1; }
            # A fresh service is started; only a running one is restarted (procd's restart on an unknown service
            # prints a misleading "Not found" from its stop phase).
            if ti_sys "$TI_FILE" running >/dev/null 2>&1; then ti_sys "$TI_FILE" restart; else ti_sys "$TI_FILE" start; fi || { TI_ERROR="$TI_FILE start failed"; return 1; }
            sleep 1
            if ti_sys "$TI_FILE" running >/dev/null 2>&1; then TI_RUNNING=yes; else TI_RUNNING=no; fi
            if ti_sys "$TI_FILE" enabled >/dev/null 2>&1; then TI_BOOT=yes; else TI_BOOT=no; fi
            ti_keep ;;
        loop)
            ti_last_moment || return 1
            # A loop of this install that is already running goes first (a re-run): the new one reads the new settings.
            ti_pid=$(cat "$(ti_base).pid" 2>/dev/null)
            if ti_is_loop "$ti_pid"; then kill "$ti_pid" 2>/dev/null || ti_sys kill "$ti_pid" 2>/dev/null; sleep 1; fi
            rm -f "$(ti_base).pid" 2>/dev/null
            ti_loop_start ;;
        docker|compose) dj_start || return 1 ;;
    esac
    if [ -n "${TI_COMMIT:-}" ]; then "$TI_COMMIT"; fi
    # Only a caller that asks for it (the join, run on the device), and only once the new service is in place.
    if [ "${TI_RETIRE_OTHERS:-0}" = 1 ] && ti_in_place; then ti_retire_others; fi
    return 0
}
# The new service is in place: a service manager accepted it (else ti_install_steps returned before this is asked), or
# the loop's supervisor runs. From then on, and not before, whatever carried the tunnel until now may go. Whether the
# new client is connected yet is not the test: while the old one holds the tunnel, the gateway refuses the new one's
# forward and its manager keeps retrying it.
ti_in_place() { [ "$TI_SERVICE" != loop ] || [ "$TI_RUNNING" = yes ]; }
# --- end of telepy-install-lib ----------------------------------------------------------------------------------
