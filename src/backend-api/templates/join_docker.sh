# --- telepy-join-docker ---------------------------------------------------------------------------------------
# The tunnel in a container (`--service docker`, `--service compose`): everything the join script does differently for
# them. A container is one more service manager, next to systemd or launchd: it runs the same launcher with the same
# settings file, mounted at the paths they have on this machine, and the client is Telepy's built-in one (a static
# telepy-carrier), so the tunnel finds its way like every other install (the SSH port first, else the web port).
#
# The image is only a shell for the launcher (BusyBox, about 4 MB). It is named by the digest of its multi-platform
# index, so every device runs the bytes that were tested, never whatever a tag points at that day.
DJ_IMAGE='docker.io/library/busybox:1.37.0-musl@sha256:ab3c17bffe320906cb217e1ef8d840a2c188a4a133b53216f6f10acb6360981d'

# DJ_ON = 1: the carrier in use is the container's (it may be for another system than this one: a Mac's Docker runs
# Linux), so it is run in a container, never directly.
DJ_ON=0
DOCKER=""
DJ_ENDPOINT=""
DJ_OPEN=0
DJ_NET="--network bridge"
DJ_FORWARD=""
DJ_NET_DESC=""

# Every run of the carrier's binary: directly, or in a container once the tunnel's client is the container's.
carrier_exec() { if [ "$DJ_ON" -eq 1 ]; then dj_run 60 "$@"; else "$@"; fi; }

# dj_run SECONDS PROGRAM ARGS…: one short-lived container with the service's own limits (no privileges, nothing
# writable). Files named by an argument are mounted read-only where they are. A run that hangs is removed: stopping
# the docker command alone would leave its container behind.
dj_run() {
    dr_secs=$1; dr_prog=$2; shift 2
    # The program at a path of its own: where it is here may lie in a folder the image closes to other accounts (/root,
    # with sudo), and then the tunnel's account could not start it there.
    dr_mounts="--mount type=bind,source=$dr_prog,target=/telepy-carrier,readonly"
    for dr_a in "$@"; do
        case "$dr_a" in /*) [ -f "$dr_a" ] && dr_mounts="$dr_mounts --mount type=bind,source=$dr_a,target=$dr_a,readonly" ;; esac
    done
    dr_rc=0
    # shellcheck disable=SC2086
    with_timeout "$dr_secs" $DOCKER run --rm --pull never --name "telepy-join-$$" --log-driver none --user "$DJ_USER" $DJ_NET \
        --read-only --cap-drop ALL --security-opt no-new-privileges $dr_mounts "$DJ_IMAGE" /telepy-carrier "$@" </dev/null || dr_rc=$?
    case "$dr_rc" in 124|137|143) $DOCKER rm -f "telepy-join-$$" >/dev/null 2>&1 || true ;; esac
    return "$dr_rc"
}

# Docker's own reason, without the line about its --help it ends with.
dj_why() { grep -v -e '^ *$' -e "^Run 'docker" -e "^See 'docker" "$TMP/docker.err" 2>/dev/null | tail -n 1; }

# Which Docker, and whether it can do this at all. Asked before anything else is decided: nothing is written and the
# token is not used when this ends the script.
dj_engine() {
    have docker || die "--service $SERVICE: there is no docker command on this machine. Install Docker (https://docs.docker.com/engine/install/), or use the command without Docker."
    # The files are on this machine, and so must the engine be: one reached over TCP or SSH would mount its own.
    dj_host=${DOCKER_HOST:-$(docker context inspect --format '{{.Endpoints.docker.Host}}' 2>/dev/null || true)}
    case "$dj_host" in
        ""|unix://*) ;;
        *) die "Docker here talks to another machine ($dj_host), which cannot reach this machine's files. Switch to the local engine (docker context use default, unset DOCKER_HOST), or run the command on that machine." ;;
    esac
    # The engine is named on every command, also with sudo (whose own choice may be another one), and kept in the
    # settings: a machine may have two (Docker Desktop and OrbStack), and the uninstall must ask the right one.
    DJ_ENDPOINT=${dj_host:-unix:///var/run/docker.sock}
    case "$DJ_ENDPOINT" in *[!A-Za-z0-9._/:-]*) die "unsupported path of Docker's socket: $DJ_ENDPOINT" ;; esac
    DOCKER="docker -H $DJ_ENDPOINT"
    dj_format='{{.OSType}}|{{.Architecture}}|{{.OperatingSystem}}|{{.SecurityOptions}}'
    # shellcheck disable=SC2086
    if ! dj_info=$(with_timeout 20 $DOCKER info --format "$dj_format" 2>"$TMP/docker.err"); then
        case "$(cat "$TMP/docker.err" 2>/dev/null)" in
            *[Pp]"ermission denied"*)
                # Only the docker commands need it; everything else stays this account's own.
                if [ "$IS_ROOT" -eq 0 ] && have sudo; then
                    note "this account may not use Docker directly: the docker commands go through sudo, which may ask for your password"
                    DOCKER="sudo $DOCKER"
                    dj_info=$($DOCKER info --format "$dj_format" 2>"$TMP/docker.err") || die "this account may not use Docker, and sudo does not help ($(dj_why)). Run the command as an account that may, or have this one added to the docker group."
                else
                    die "this account may not use Docker. Run the command with sudo, or join the docker group."
                fi ;;
            *) die "Docker does not answer: $(dj_why). Is it running?" ;;
        esac
    fi
    dj_os=${dj_info%%|*}; dj_rest=${dj_info#*|}
    dj_arch=${dj_rest%%|*}; dj_rest=${dj_rest#*|}
    DJ_ENGINE=$(jstr "${dj_rest%%|*}"); dj_security=${dj_rest#*|}
    [ "$dj_os" = linux ] || die "this Docker runs $dj_os containers; the tunnel needs Linux ones."
    if [ "$SERVICE" = compose ]; then
        # shellcheck disable=SC2086
        with_timeout 20 $DOCKER compose version >/dev/null 2>&1 || die "Docker Compose is not available here (the Compose plugin: docker compose). Install it, or use the Docker command (--service docker)."
    fi
    # The binary is for the engine's Linux, which need not be this machine's system.
    dj_keep_os=$OS; dj_keep_arch=$ARCH; dj_keep_target=$CARRIER_TARGET
    OS=Linux; ARCH=$dj_arch; carrier_target; DJ_TARGET=$CARRIER_TARGET
    OS=$dj_keep_os; ARCH=$dj_keep_arch; CARRIER_TARGET=$dj_keep_target
    [ -n "$DJ_TARGET" ] || die "Telepy has no built-in client for Docker on $dj_arch. Use the command without Docker."
    # Under rootless Docker the account itself is the container's root; any other number would be a stranger.
    case "$dj_security" in *name=rootless*) DJ_OWNER=0:0; DJ_USER=0:0 ;; *) DJ_OWNER="$TARGET_UID:$(id -g "$TARGET_USER")"; DJ_USER="$(id -u):$(id -g)" ;; esac
    note "docker: $DJ_ENGINE ($dj_arch)$([ -z "$(dj_sudo)" ] || printf ', through sudo')"
}

# The first of these ways (named, host, gateway) on which a container finds this machine's own SSH server, into DJ_NET,
# DJ_NET_DESC and DJ_FORWARD; what was seen on the others into dj_seen.
dj_way() {
    DJ_FORWARD=""; dj_seen=""
    for dj_try in $1; do
        case "$dj_try" in
            host) DJ_NET="--network host"
                case "$SSH_HOST" in *:*) dj_at="[$SSH_HOST]:$SSH_PORT" ;; *) dj_at="$SSH_HOST:$SSH_PORT" ;; esac
                DJ_NET_DESC="this machine's network" ;;
            gateway) DJ_NET="--network bridge --add-host host.docker.internal:host-gateway"; dj_at="host.docker.internal:$SSH_PORT"; DJ_NET_DESC="Docker's bridge, this machine as host.docker.internal" ;;
            named) DJ_NET="--network bridge"; dj_at="host.docker.internal:$SSH_PORT"; DJ_NET_DESC="Docker's network, this machine as host.docker.internal" ;;
        esac
        # With the --forward the tunnel will have: an address the client cannot read shows here, not after the exchange.
        dj_out=$(builtin_probe --no-proxy --user "$TARGET_USER" --server "$dj_at" --forward "0:$dj_at") || true
        dj_key=$(printf '%s\n' "$dj_out" | sed -n 's/^HOST_KEY=//p' | head -n 1 | cut -d' ' -f1,2)
        # The key alone is not enough: it also arrives in an exchange that breaks off afterwards.
        printf '%s\n' "$dj_out" | grep -qx 'PROBE=ok' || dj_key=""
        if [ -z "$dj_key" ]; then dj_seen="$dj_seen
      $DJ_NET_DESC: no answer at $dj_at"; continue; fi
        case "$HOST_KEYS_JSON" in
            *"\"$dj_key\""*) DJ_FORWARD=$dj_at; break ;;
            *) dj_seen="$dj_seen
      $DJ_NET_DESC: another SSH server answers at $dj_at (not this machine's)" ;;
        esac
    done
}

# The container's client and its way to this machine's SSH server. After the server itself was checked from this
# machine: the host keys proven there are the measure here, never learned from inside a container, where 127.0.0.1
# may be the SSH server of the virtual machine Docker runs in.
dj_prepare() {
    step "Preparing the container"
    # A container of this device's tunnel in another engine would go on running next to the new one.
    for dj_f in "$SSH_DIR"/telepy-*.install; do
        [ -f "$dj_f" ] && grep -qxF -- "SERVER=$TELEPY_URL" "$dj_f" || continue
        dj_e=$(sed -n 's/^DOCKER_HOST=//p' "$dj_f" | tail -n 1)
        case "$dj_e" in ""|"$DJ_ENDPOINT") continue ;; esac
        dj_i=$(sed -n 's/^INSTALL_ID=//p' "$dj_f" | tail -n 1)
        dj_c=$(with_timeout 15 docker -H "$dj_e" ps -aq --filter "label=telepy.install=$dj_i" 2>/dev/null) || continue
        # The same engine by another path (/run and /var/run) shows the same container.
        # shellcheck disable=SC2086
        [ -n "$dj_c" ] && [ "$dj_c" != "$($DOCKER ps -aq --filter "label=telepy.install=$dj_i" 2>/dev/null)" ] || continue
        die "this device's tunnel already runs in a container of another Docker here ($dj_e; the one in use now is $DJ_ENDPOINT). Switch back to that one (docker context use), or remove it first: sh ${dj_f%.install}.sh uninstall. Nothing was changed."
    done
    # shellcheck disable=SC2086
    if ! $DOCKER image inspect "$DJ_IMAGE" >/dev/null 2>&1; then
        note "getting the BusyBox image the tunnel runs in (about 4 MB)"
        $DOCKER pull -q "$DJ_IMAGE" >/dev/null 2>"$TMP/docker.err" || die "Docker could not get $DJ_IMAGE: $(dj_why)"
    fi
    dj_ok=0
    case "$HOST_KEYS_JSON" in *\"ssh-ed25519\ *|*\"ecdsa-*) dj_ok=1 ;; esac
    [ "$dj_ok" -eq 1 ] || die "this machine's SSH server only has an RSA host key, which the client in the container cannot check. Create an ed25519 one (ssh-keygen -A, then restart the SSH server), or use the command without Docker."
    CARRIER=""; CARRIER_TARGET=$DJ_TARGET; DJ_ON=1
    builtin_client || die "the tunnel's client for the container is not available: $CARRIER_WHY. Ask the Telepy admin to make telepy-carrier available (telepy-server fetch-carriers), or use the command without Docker."
    # Read by the tunnel's account in the check before the registration; its folder is closed to everyone else.
    chmod 755 "$WS_BIN"
    # A Linux engine shares this machine's network: with it the address is the one checked above, whatever a firewall
    # does to Docker's bridge. Docker Desktop, OrbStack and the like run in a virtual machine: their name for this
    # machine comes first.
    case "$OS" in Darwin) dj_tries="named gateway host" ;; *) dj_tries="host gateway named" ;; esac
    dj_way "$dj_tries"
    if [ -z "$DJ_FORWARD" ] && sshd_wait; then dj_way "$dj_tries"; fi
    [ -n "$DJ_FORWARD" ] || die "a container cannot reach this machine's SSH server, so Telepy could not log in through it. Tried:$dj_seen
      Let Docker's network reach port $SSH_PORT (a firewall such as ufw often blocks it), or use the command without Docker. Nothing was registered."
    note "the container reaches this machine's SSH server at $DJ_FORWARD ($DJ_NET_DESC; host key checked)"
    # A Compose too old for the file says so now, not after the registration. The same text, with an id of no install.
    if [ "$SERVICE" = compose ]; then
        TI_ID=check000; TI_DIR=$SSH_DIR; TI_FILE="$SSH_DIR/telepy-docker-compose-$TI_ID.yml"; KEY="$SSH_DIR/telepy_tunnel_ed25519"
        # shellcheck disable=SC2086
        dj_compose_text | $DOCKER compose -p "$(dj_name)" -f - config -q >/dev/null 2>"$TMP/docker.err" \
            || die "this Docker Compose does not accept the tunnel's file: $(dj_why). Update it, or use the Docker command (--service docker). Nothing was registered."
        TI_ID=""; TI_DIR=""; TI_FILE=""; KEY=""
    fi
}

# Can the service's own account in the container read the key? The mapping of accounts between Docker and this
# machine is the engine's business (user namespaces, SELinux, a snap that may not see hidden folders), so it is
# tried, with the key it will use, before the token is.
dj_check_key() {
    [ "$IS_ROOT" -eq 0 ] || chown "$TARGET_USER:$TARGET_GROUP" "$KEY" "$KEY.pub" 2>/dev/null || true
    dj_keep_user=$DJ_USER; DJ_USER=$DJ_OWNER
    dj_pub=$(carrier_exec "$SSH_BIN" keygen -y "$KEY" 2>"$TMP/docker.err" | cut -d' ' -f1,2) || dj_pub=""
    DJ_USER=$dj_keep_user
    [ "$dj_pub" != "$(printf '%s' "$PUBLIC_KEY" | cut -d' ' -f1,2)" ] || return 0
    drop_new_key
    case "$(cut -d' ' -f1 < "$KEY.pub" 2>/dev/null)" in
        ssh-ed25519|"") ;;
        *) die "this device's tunnel key ($KEY) is not an ed25519 key, the only kind the client in the container uses. Use the command without Docker. Nothing was registered." ;;
    esac
    die "the container cannot read the tunnel's key $KEY (as $DJ_OWNER): $(dj_why). Docker's user mapping (userns-remap), SELinux or a Docker installed as a snap can cause this; use the command without Docker. Nothing was registered."
}

# "sudo " when the docker commands go through it. (A function: the bash of macOS cannot read a case inside "$( )".)
dj_sudo() { case "$DOCKER" in sudo*) printf 'sudo ' ;; esac; }
dj_name() { printf 'telepy-%s' "$TI_ID"; }
dj_files() { printf '%s\n' "$(ti_conf)" "$(ti_launcher)" "$(ti_base).known_hosts" "$(ti_base)-ws.bin" "$KEY"; }

# The compose file. Plain values only: every path was checked to be letters, digits and . _ / - above.
dj_compose_text() {
    printf '# Telepy reverse tunnel %s. Start, stop or look at it with:\n#   docker compose -p %s -f %s up -d | down | logs -f\n' "$TI_ID" "$(dj_name)" "$TI_FILE"
    printf '# What the tunnel does is in %s; the container only runs it.\n' "$(ti_conf)"
    printf 'services:\n  telepy-tunnel:\n    image: %s\n    container_name: %s\n    restart: unless-stopped\n    user: "%s"\n' "$DJ_IMAGE" "$(dj_name)" "$DJ_OWNER"
    case "$DJ_NET" in
        *"--network host"*) printf '    network_mode: host\n' ;;
        *) printf '    network_mode: bridge\n'
           case "$DJ_NET" in *host-gateway*) printf '    extra_hosts:\n      - "host.docker.internal:host-gateway"\n' ;; esac ;;
    esac
    printf '    read_only: true\n    cap_drop: [ALL]\n    security_opt: ["no-new-privileges:true"]\n'
    # Docker's default log has no limit.
    printf '    logging:\n      driver: json-file\n      options:\n        max-size: "1m"\n        max-file: "1"\n'
    printf '    labels:\n      telepy.install: "%s"\n    command: ["sh", "%s"]\n    volumes:\n' "$TI_ID" "$(ti_launcher)"
    for dc_f in $(dj_files); do
        # create_host_path: a missing file is an error, not a folder Docker makes up.
        printf '      - type: bind\n        source: %s\n        target: %s\n        read_only: true\n        bind:\n          create_host_path: false\n' "$dc_f" "$dc_f"
    done
}

# --- one exchange --------------------------------------------------------------------------------------------
# Replacing an install that is, or becomes, a container is all or nothing. Before the first file of the install is
# replaced, the whole set (settings, launcher, pinned host keys, client, compose file) is copied to
# telepy-<id>.before; the copy goes when the new service is in place, and every other end of the run puts it back.
# A copy that is still there when a run starts belongs to one that was cut off: what it left is put right first.
#
# The functions of that copy, as text: the exchange itself runs them in a shell of its own (dj_swap_text).
# $1 = the install's files without their endings (…/telepy-<id>). Paths are letters, digits and . _ / - only.
dj_set_text() {
    cat <<'TELEPY_SET'
set_of() { printf '%s\n' "$1.install" "$1.sh" "$1.known_hosts" "$1-ws.bin" "$1-ws.py" "${1%/*}/telepy-docker-compose-${1##*/telepy-}.yml"; }
# Only from inside the copy's folder, and only names the files of an install have. A copy that is done with first gets
# another name: half a copy must never be taken for one to go back to.
clear() { [ ! -d "${1:?}" ] || { ( cd "$1" && rm -f ./telepy-* ./.DS_Store ); rmdir "$1"; }; }
forget() {
    clear "$1.before-new"; clear "$1.before-done"
    [ ! -d "$1.before" ] || { mv "$1.before" "$1.before-done" && clear "$1.before-done"; }
}
keep() {
    forget "$1"
    mkdir "$1.before-new" && chmod 700 "$1.before-new" || return 1
    for s_f in $(set_of "$1"); do [ ! -f "$s_f" ] || cp -p "$s_f" "$1.before-new/" || { clear "$1.before-new"; return 1; }; done
    echo "$2" > "$1.before-new/telepy-owner" && mv "$1.before-new" "$1.before"
}
# A file that was not there before goes; the copy stays until the caller is done with it.
restore() {
    [ -d "$1.before" ] || return 0
    # Every copy names its owner: without that this is not one that can be read, and nothing may go for lack of it.
    [ -r "$1.before/telepy-owner" ] || return 1
    for s_f in $(set_of "$1"); do
        if [ -f "$1.before/${s_f##*/}" ]; then cp -p "$1.before/${s_f##*/}" "$s_f.telepy-new" && mv -f "$s_f.telepy-new" "$s_f" || return 1
        else ( cd "${s_f%/*}" && rm -f "./${s_f##*/}" ); fi
    done
}
TELEPY_SET
}
dj_set() { sh -c "$(dj_set_text)
$1 \"\$1\" \"\$2\"" telepy-set "$DJ_BASE" "$$"; }

# Which Docker an earlier install used, for a run that did not ask for a container itself. $1 = its settings.
dj_reach() {
    [ -z "$DOCKER" ] || return 0
    have docker || return 1
    dr_e=$(sed -n 's/^DOCKER_HOST=//p' "$1" 2>/dev/null | tail -n 1)
    dr_d="docker${dr_e:+ -H $dr_e}"
    # shellcheck disable=SC2086
    dr_said=$(with_timeout 15 $dr_d ps -q 2>&1) && { DOCKER=$dr_d; return 0; }
    case "$dr_said" in *[Pp]"ermission denied"*) ;; *) return 1 ;; esac
    # shellcheck disable=SC2086
    if [ "$IS_ROOT" -eq 0 ] && have sudo && sudo $dr_d ps -q >/dev/null 2>&1; then DOCKER="sudo $dr_d"; return 0; fi
    return 1
}
# Is the run that made the copy still at it (its own terminal may be gone)? It is given time to finish.
dj_owner_runs() {
    dj_p=$(cat "$DJ_BASE.before/telepy-owner" 2>/dev/null)
    case "$dj_p" in ""|*[!0-9]*) return 1 ;; esac
    kill -0 "$dj_p" 2>/dev/null || return 1
    if [ -r "/proc/$dj_p/cmdline" ]; then dj_a=$(tr '\000' ' ' < "/proc/$dj_p/cmdline" 2>/dev/null); else dj_a=$(ps -o args= -p "$dj_p" 2>/dev/null); fi
    case "$dj_a" in *--token*) return 0 ;; esac
    return 1
}
# An earlier run was cut off (a power cut, a kill) before it was done: its files and its container go back to how they
# were. The copy goes only when that worked.
dj_recover() {
    dj_i=0
    while dj_owner_runs; do
        [ "$dj_i" -lt 30 ] || die "another run of this command is replacing this tunnel's service right now. Let it finish, then run this again."
        [ "$dj_i" -ne 0 ] || say "another run of this command is still at work here; waiting for it"
        dj_i=$((dj_i + 1)); sleep 1
    done
    [ -d "$DJ_BASE.before" ] || return 0
    dj_rec="$DJ_BASE.before/telepy-$INSTALL_ID.install"
    [ -r "$DJ_BASE.before/telepy-owner" ] || die "an earlier run was cut off, and its copy of this tunnel's files ($DJ_BASE.before) cannot be read by this account. Run the command again with sudo."
    say "an earlier run was cut off while it replaced this tunnel's service: putting that right first"
    # The tunnel may have been a service of the machine before: then only the settings of the run that was cut off name the
    # Docker it had started a container in.
    dj_eng=$dj_rec; grep -q '^DOCKER_HOST=' "$dj_rec" 2>/dev/null || dj_eng=$RECORD
    if have docker; then dj_reach "$dj_eng" || die "Docker does not answer. Start it and run the command again."; fi
    dj_was=$(sed -n 's/^SERVICE=//p' "$dj_rec" 2>/dev/null | tail -n 1)
    dj_set restore || die "cannot put back the files in $DJ_BASE.before"
    if [ -n "$DOCKER" ]; then
        dj_n="telepy-$INSTALL_ID"
        dj_old=$(dj_ids "name=^/$dj_n-old\$") && dj_now=$(dj_ids "name=^/$dj_n\$") || die "Docker does not answer. Start it and run the command again."
        # shellcheck disable=SC2086
        if [ -n "$dj_old" ]; then
            [ -z "$dj_now" ] || $DOCKER rm -f "$dj_now" >/dev/null 2>&1 || true
            $DOCKER rename "$dj_old" "$dj_n" >/dev/null && $DOCKER start "$dj_n" >/dev/null || die "cannot bring back the container $dj_n-old"
        elif [ "$dj_was" != docker ] && [ "$dj_was" != compose ]; then
            # The tunnel was a service of the machine: a container of it is what the run that was cut off had started.
            dj_l=$(dj_ids "label=telepy.install=$INSTALL_ID") || die "Docker does not answer. Start it and run the command again."
            for dj_c in $dj_l; do $DOCKER rm -f "$dj_c" >/dev/null 2>&1 || die "cannot remove the container $dj_c the earlier run had started"; done
        elif [ "$dj_was" = compose ] && [ -z "$dj_now" ]; then
            $DOCKER compose -p "$dj_n" -f "$SSH_DIR/telepy-docker-compose-$INSTALL_ID.yml" up -d --pull never >/dev/null 2>&1 || die "cannot bring back the container $dj_n from its compose file"
        fi
    fi
    dj_set forget || true
}
# Called once the install id is known, before anything of the install is replaced.
dj_open() {
    DJ_BASE="$SSH_DIR/telepy-$INSTALL_ID"
    # (Putting an earlier run right may take away what carries the terminal this runs in, see below.)
    [ ! -d "$DJ_BASE.before" ] || { trap '' HUP; dj_recover; }
    # A container ran the tunnel, or may still be in the engine these settings name (dj_settled).
    if [ "$IN_CONTAINER" -eq 0 ]; then grep -qE '^(SERVICE=(docker|compose)|DOCKER_HOST=)' "$RECORD" 2>/dev/null || return 0; fi
    # When this is run through the tunnel (Telepy's web terminal), the terminal goes with the old service. The rest must
    # happen anyway, so a hangup is ignored until the new service is in place and the old one gone (dj_over).
    trap '' HUP
    # Nothing before this run: nothing to come back to. (The first joins, October 2026, wrote a loop and no settings.)
    [ -f "$RECORD" ] || [ -f "$LAUNCHER" ] || return 0
    [ "$IN_CONTAINER" -eq 1 ] || dj_reach "$RECORD" || true
    dj_set keep || die "cannot keep a copy of this install's files in $DJ_BASE.before, so nothing was replaced"
    DJ_OPEN=1
}
# The new service is in place (called before what ran before is retired) / the run ended before that.
dj_done() { [ "$DJ_OPEN" -eq 0 ] || { DJ_OPEN=0; dj_set forget || true; }; }
dj_undo() {
    [ "$DJ_OPEN" -eq 1 ] || return 0
    DJ_OPEN=0
    # A service that was half set up in place of a container would start a second client at the next boot (one that was
    # there before stays). In a shell of its own: whatever happens there, the files go back.
    if [ "$IN_CONTAINER" -eq 0 ] && [ -n "${TI_FILE:-}" ] && grep -qE '^SERVICE=(docker|compose)' "$DJ_BASE.before/telepy-$INSTALL_ID.install" 2>/dev/null; then ( ti_stop_service ) >/dev/null 2>&1 || true; fi
    dj_set restore && dj_set forget
}
# Signals as they were (set in dj_open and dj_start).
dj_over() { trap - HUP; trap 'exit 130' INT; trap 'exit 143' TERM; }

# Containers matching one filter, by their full id. Fails when Docker does not answer: never taken for "none".
# shellcheck disable=SC2086
dj_ids() { $DOCKER ps -aq --no-trunc --filter "$1" 2>/dev/null; }
# This install's containers, by label, whatever they are called now: is one there / remove them. A Docker that cannot
# be asked counts as "there": the caller then says what may be left.
dj_found() {
    have docker || return 1
    [ -n "$DOCKER" ] || return 0
    dj_c=$(dj_ids "label=telepy.install=$TI_ID") || return 0
    [ -n "$dj_c" ]
}
dj_remove() {
    [ -n "$DOCKER" ] || return 1
    dj_l=$(dj_ids "label=telepy.install=$TI_ID") || return 1
    for dj_c in $dj_l; do $DOCKER rm -f "$dj_c" >/dev/null 2>&1 || return 1; done
}
# No container of this install is left: the settings of what runs now stop naming the engine. Until then they do
# (DOCKER_HOST next to another SERVICE), so the next run still knows where to look.
dj_settled() {
    grep -q '^DOCKER_HOST=' "$(ti_conf)" 2>/dev/null || return 0
    # Written into a copy that has the owner and mode already: at no moment is the file one the service cannot read.
    dj_t="$(ti_conf).telepy-new"
    cp -p "$(ti_conf)" "$dj_t" && grep -v '^DOCKER_HOST=' "$(ti_conf)" > "$dj_t" && mv -f "$dj_t" "$(ti_conf)"
}

# Start the container in place of the one before it. Called by the shared installer once every file is written and
# the launcher accepted the settings.
#
# The new one is made (docker) or its file accepted (compose) before the running one is touched. The exchange itself is
# one script apart from this shell, which nothing interrupts. The old container is only set aside under another
# name; when the new one cannot run it comes back.
dj_start() {
    dj_n=$(dj_name)
    # shellcheck disable=SC2086
    if [ "$TI_SERVICE" = compose ]; then
        dj_compose_text | ti_put "$TI_FILE.new" 644 || { TI_ERROR="cannot write $TI_FILE.new"; return 1; }
        if ! dj_said=$($DOCKER compose -p "$dj_n" -f "$TI_FILE.new" config -q 2>&1); then
            rm -f "$TI_FILE.new"
            TI_ERROR="Docker Compose refused the file: $(printf '%s' "$dj_said" | tail -n 1)"; return 1
        fi
    else
        dj_mounts=""
        for dj_f in $(dj_files); do dj_mounts="$dj_mounts --mount type=bind,source=$dj_f,target=$dj_f,readonly"; done
        $DOCKER rm -f "$dj_n-new" >/dev/null 2>&1
        if ! dj_said=$($DOCKER create --pull never --name "$dj_n-new" --label "telepy.install=$TI_ID" --restart unless-stopped --user "$DJ_OWNER" $DJ_NET \
            --read-only --cap-drop ALL --security-opt no-new-privileges --log-driver json-file --log-opt max-size=1m --log-opt max-file=1 \
            $dj_mounts "$DJ_IMAGE" sh "$(ti_launcher)" 2>&1); then
            $DOCKER rm -f "$dj_n-new" >/dev/null 2>&1
            TI_ERROR="Docker could not make the container: $(printf '%s' "$dj_said" | tail -n 1)"; return 1
        fi
    fi
    # shellcheck disable=SC2086
    ti_last_moment || { rm -f "$TI_DIR/telepy-docker-compose-$TI_ID.yml.new"; $DOCKER rm -f "$dj_n-new" >/dev/null 2>&1; return 1; }
    : > "$TMP/swap.out"
    # From here the copy of the files is the exchange's: it puts them back, or lets them go.
    DJ_OPEN=0
    trap '' HUP INT TERM
    sh -c "$(dj_set_text; dj_swap_text)" telepy-swap "$DJ_BASE" "$TI_SERVICE" "$DOCKER" </dev/null >"$TMP/swap.out" 2>&1
    if grep -qx TELEPY-STARTED "$TMP/swap.out"; then TI_RUNNING=yes; TI_BOOT=yes; return 0; fi
    TI_ERROR="the container did not start: $(grep -v '^TELEPY-' "$TMP/swap.out" | tail -n 3 | tr '\n' ' ')"
    if grep -qx TELEPY-BACK "$TMP/swap.out"; then TI_ERROR="$TI_ERROR(the container from before this run is back)"; fi
    return 1
}
# $1 = the install's files without their endings, $2 = docker | compose, $3 = the docker command.
dj_swap_text() {
    cat <<'TELEPY_SWAP'
trap '' HUP INT TERM
b=$1; kind=$2; D=$3; n=${b##*/}; id=${n#telepy-}; yml="${b%/*}/telepy-docker-compose-$id.yml"; fresh=""; aside=0; own=0; old=""
named() { $D ps -aq --no-trunc --filter "name=^/$1\$"; }
up() { $D compose -p "$n" -f "$yml" up -d --remove-orphans --pull never "$@"; }
# Nothing that ran before was touched yet.
quit() {
    echo "$1"
    [ -z "$fresh" ] || $D rm -f "$fresh" >/dev/null 2>&1
    rm -f "$yml.new"
    restore "$b" && forget "$b"
    [ -z "$old" ] || echo TELEPY-BACK
    exit 1
}
# Only what this run started goes; the files are back before the old container starts, which reads them then.
back() {
    for c in $(named "$n"); do [ "$c" = "$old" ] || $D rm -f "$c" >/dev/null 2>&1; done
    [ -z "$fresh" ] || $D rm -f "$fresh" >/dev/null 2>&1
    rm -f "$yml.new"
    restore "$b" || exit 1
    if [ "$aside" = 1 ]; then $D rename "$old" "$n" && $D start "$n" >/dev/null || exit 1
    elif [ "$own" = 1 ]; then up >/dev/null 2>&1 || exit 1; fi
    forget "$b"
    [ -z "$old" ] || echo TELEPY-BACK
    exit 1
}
# What runs now, by this install's label (it may have been renamed); its own name first.
# (Compose makes no container ahead; only docker's own is kept out of it.)
fresh=""
if [ "$kind" = docker ]; then fresh=$(named "$n-new") || quit "Docker does not say what runs now"; fi
all=$($D ps -aq --no-trunc --filter "label=telepy.install=$id") && old=$(named "$n") || quit "Docker does not say what runs now"
if [ -z "$old" ]; then for c in $all; do [ "$c" = "$fresh" ] || { old=$c; break; }; done; fi
if [ -n "$old" ]; then
    project=$($D inspect -f '{{index .Config.Labels "com.docker.compose.project"}}' "$old") || quit "Docker does not say what runs now"
    if [ "$kind" = compose ] && [ "$project" = "$n" ]; then
        # Compose replaces a container of its own project itself, and brings it back from the file it had.
        own=1
        $D compose -p "$n" -f "$b.before/${yml##*/}" config -q >/dev/null 2>&1 || quit "the compose file of the running container is gone or broken ($yml), so it could not come back if the new one failed. Remove it first ($D rm -f $old) and run the command again."
    else
        left=$(named "$n-old") || quit "Docker does not say what runs now"
        [ -z "$left" ] || [ "$left" = "$old" ] || $D rm -f "$left" >/dev/null 2>&1
        [ "$left" = "$old" ] || $D rename "$old" "$n-old" || quit "could not set the running container aside"
        aside=1
        $D stop -t 5 "$old" >/dev/null 2>&1
    fi
fi
if [ "$kind" = compose ]; then
    mv -f "$yml.new" "$yml" || back
    up --force-recreate || back
else
    $D rename "$n-new" "$n" || back
    $D start "$n" >/dev/null || back
fi
# Up is not enough: a launcher that cannot read its files, or a client that refuses its options or the host key, ends
# again and again with a code of its own. One that ended because Telepy was not there yet is fine: Docker starts it again.
seen=0
for i in 1 2 3 4; do
    sleep 1
    code=$($D inspect -f '{{.State.ExitCode}}' "$n" 2>/dev/null) || continue
    seen=1
    case "$code" in 2|3|6[4-9]|7[0-8]|126|127) $D logs --tail 3 "$n" 2>&1; back ;; esac
done
[ "$seen" = 1 ] || back
# In place. Any other container of this install goes (the one set aside, one left by a run that was cut off): only when it
# is certain which one is the new one.
[ "$aside" = 0 ] || $D rm -f "$old" >/dev/null 2>&1
new=$(named "$n") || new=""
if [ -n "$new" ]; then for c in $($D ps -aq --no-trunc --filter "label=telepy.install=$id"); do [ "$c" = "$new" ] || $D rm -f "$c" >/dev/null 2>&1; done; fi
# A container of docker's own now, compose's before: its file would start a second one.
[ "$kind" = compose ] || rm -f "$yml"
forget "$b"
echo TELEPY-STARTED
TELEPY_SWAP
}
# --- end of telepy-join-docker ----------------------------------------------------------------------------------
