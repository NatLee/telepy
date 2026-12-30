#!/usr/bin/env bash
# scripts/vpn-lab/v6.sh <a Linux telepy> — `telepy vpn` 把 IPv6 收進來拒絕掉，六種情況各跑一次（各一個容器）。
# 跑的是有 root 權限的那一半（`telepy _vpn … --block-v6`，不必有伺服器與裝置），問的是核心自己：往 IPv6 網際網路的路走哪張網卡。
# 規則在 .claude/rules/cli-vpn-all.md（「The `IPv6` line tells what happened」）。要 Docker；執行檔要是容器那種 CPU 的 Linux 版：
#   docker run --rm -v "$PWD":/w -w /w/src/cli -e CARGO_TARGET_DIR=/w/target-linux rust:slim cargo build --locked --bin telepy
#
# `telepy vpn` taking IPv6 in and refusing it, in six cases (a container each). What runs is the half with
# root rights (`telepy _vpn … --block-v6`: no server, no device), and the kernel itself is asked which device the way to
# the IPv6 internet goes by. The rules: .claude/rules/cli-vpn-all.md ("The `IPv6` line tells what happened"). Needs
# Docker, and a Linux telepy for the containers' CPU (the command above builds one). SHOW=1 prints what each case said.
set -u
[ $# -eq 1 ] && [ -f "$1" ] || { echo "usage: scripts/vpn-lab/v6.sh <a Linux telepy>" >&2; exit 2; }
BIN=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
IMAGE=telepy-vpn-lab:1
docker image inspect "$IMAGE" >/dev/null 2>&1 || printf 'FROM ubuntu:24.04\nRUN apt-get update -qq && apt-get install -y -qq --no-install-recommends iproute2 >/dev/null && rm -rf /var/lib/apt/lists/*\n' | docker build -q -t "$IMAGE" - >/dev/null || exit 2

# 容器裡跑的。`run`：起來三秒，中途問一次路，再請它收工。`way_out`：一張有 IPv6 位址與預設路由的網卡。`no_routes`：IPv6 的路由加不上。
# What runs inside. `run`: up for three seconds, the way asked half way, then told to stop. `way_out`: a device with an
# IPv6 address and a default route. `no_routes`: the IPv6 routes can't be added.
INSIDE='
run() {
    (timeout --preserve-status -s INT 4 /telepy _vpn --socks 127.0.0.1:9 --net 0.0.0.0/0 "$@" 2>&1; echo "exit $?") &
    # 兩個半邊各問一個位址：`::/1` 裡的（網際網路）和 `8000::/1` 裡的（私有的那一段）。/ An address of each half is asked: one in `::/1` (the internet), one in `8000::/1` (the private range).
    # 只留「dev 哪一張」：其餘的寫法每一版 iproute2 不一樣（有的多一段 `from ::`）。/ Only "dev which one" is kept: the rest differs between versions of iproute2 (some add `from ::`).
    by() { ip -6 route get "$1" 2>&1 | head -1 | grep -o "dev [a-z0-9]*" || echo "no route"; }
    sleep 2.5; echo "way: $(by 2606:4700::1111)"; echo "upper: $(by fd12:3456:789a::1)"; wait
    echo "devices left: $(ip -o link show type tun | wc -l)"
}
way_out() { ip link add d0 type dummy && ip link set d0 up && ip -6 addr add 2001:db8::5/64 dev d0 nodad && ip -6 route add default via 2001:db8::1 dev d0; }
no_routes() {
    real=$(command -v ip); mkdir -p /usr/local/sbin
    printf "#!/bin/sh\ncase \"\$*\" in *-6*replace*) echo \"RTNETLINK answers: Operation not permitted\" >&2; exit 2;; esac\nexec %s \"\$@\"\n" "$real" > /usr/local/sbin/ip
    chmod +x /usr/local/sbin/ip
}
'
failed=0
# case <名稱> <docker 的參數> -- <容器裡做的事> -- <輸出裡要有的>… [! <不能有的>]
# case <name> <docker's arguments> -- <what to do inside> -- <what the output has to hold>… [! <what it must not>]
case_() {
    local name=$1 args=() inside want out wrong=""
    shift
    while [ "$1" != "--" ]; do args+=("$1"); shift; done
    shift; inside=$1; shift 2
    out=$(docker run --rm --init --cap-add NET_ADMIN --device /dev/net/tun -v "$BIN:/telepy:ro" ${args[@]+"${args[@]}"} "$IMAGE" sh -c "$INSIDE $inside" 2>&1)
    for want in "$@"; do
        case $want in
            '!'*) printf '%s' "$out" | grep -qF -- "${want#!}" && wrong="$wrong; says \"${want#!}\"" ;;
            *) printf '%s' "$out" | grep -qF -- "$want" || wrong="$wrong; no \"$want\"" ;;
        esac
    done
    if [ -z "$wrong" ]; then echo "ok    $name"; else failed=$((failed + 1)); echo "WRONG $name${wrong}"; fi
    # 不對的時候印出它說了什麼；SHOW=1 每一種都印。/ What it said, for a wrong one; SHOW=1 prints every case's.
    if [ -n "$wrong" ] || [ -n "${SHOW:-}" ]; then printf '%s\n' "$out" | sed 's/^/      /'; fi
}
ON='--sysctl net.ipv6.conf.all.disable_ipv6=0'
case_ "IPv6 turned off: up, and nothing to refuse" --sysctl net.ipv6.conf.all.disable_ipv6=1 --sysctl net.ipv6.conf.default.disable_ipv6=1 -- 'run --block-v6' -- \
    "VPN up" "no way out over IPv6" "way: no route" "exit 0" "devices left: 0" '!refused while it runs'
case_ "Docker as it is: taken in and refused" -- 'run --block-v6' -- \
    "VPN up" "refused while it runs" "way: dev tun" "upper: dev tun" "exit 0" "devices left: 0"
case_ "a way out over IPv6: taken in and refused" $ON -- 'way_out && run --block-v6' -- \
    "VPN up" "refused while it runs" "way: dev tun" "upper: dev tun" "exit 0" "devices left: 0" '!dev d0'
case_ "a way out, and the routes can't be added: not started" $ON -- 'way_out && no_routes && run --block-v6' -- \
    "so the VPN was not started" "--keep-ipv6" "Operation not permitted" "way: dev d0" "exit 1" "devices left: 0" '!VPN up'
case_ "the same computer with --keep-ipv6 (nothing asked of IPv6): up, and says so" $ON -- 'way_out && no_routes && run' -- \
    "VPN up" "stays on your own network (--keep-ipv6)" "way: dev d0" "exit 0" "devices left: 0" '!refused while it runs'
case_ "--keep-ipv6 with IPv6 turned off: up, and says there is no IPv6 to leave by" --sysctl net.ipv6.conf.all.disable_ipv6=1 --sysctl net.ipv6.conf.default.disable_ipv6=1 -- 'run' -- \
    "VPN up" "no way out over IPv6" "way: no route" "exit 0" "devices left: 0" '!stays on your own network'
echo "$failed wrong"
[ "$failed" -eq 0 ]
