#!/usr/bin/env bash
# watch.sh 與 found.sh 的每一種情況，一張表跑完：Windows 和 QEMU 由這裡的函式扮演，一個 sleep 就是一格（十秒），所以八十分鐘的等待
# 幾秒就走完。表的每一列：情境、該得出的結論（stuck）、重置了幾次、found.sh 的結束碼、它那句話裡該有的字。
# 這裡守的是「怪對了對象」：Windows 還在走卻沒下文（腳本或 telepy 的事）不能說成 VM 的事，反過來也不行；看不出來就說看不出來。
# VM 實際上長什麼樣子（卡住的開機每顆 CPU 都閒著、整台停住時畫面上的時鐘不走）是在 GitHub 上量的，見 .claude/rules/windows-lab.md。
#
# Every case of watch.sh and found.sh as one table: Windows and QEMU are played by the functions here, and one sleep is one step
# (ten seconds), so an eighty-minute wait takes seconds. A row: the scenario, the verdict it has to come to (stuck), how many
# resets, found.sh's exit code, and words its sentence has to hold.
# What is guarded is who gets the blame: a Windows that goes on and says nothing (the script's or telepy's affair) must not be
# called the VM's, nor the other way round; what can't be told is said to be so.
# What a VM really looks like (every CPU idle in a boot that got stuck, the clock on the screen standing still when the whole VM
# stops) was measured on GitHub: .claude/rules/windows-lab.md.
#
#   bash scripts/windows-lab/clean/watch.test.sh            every row
#   bash scripts/windows-lab/clean/watch.test.sh p1-frozen  one row, with what the two scripts printed
here=$(cd "$(dirname "$0")" && pwd)

# scenario | stuck | resets | exit | words in found.sh's output
table='
normal                 | -       | 0 | 0 | all as it should be
slow-part-one          | -       | 0 | 0 | all as it should be
boot-reset-ok          | -       | 1 | 0 | all as it should be, after 1 reset
boot-forever           | boot    | 2 | 1 | stuck in its boot: the VM
up-silent              | up      | 0 | 1 | the script or telepy is stuck there
spoke-then-silent      | up      | 0 | 1 | the script or telepy is stuck there
share-failed           | up      | 0 | 1 | the script or telepy is stuck there
part1-before-its-line  | boot    | 2 | 1 | stuck in its boot: the VM
part1-half-written     | boot    | 2 | 1 | stuck in its boot: the VM
late-line-after-reset  | boot    | 2 | 1 | stuck in its boot: the VM
boot-port-never-told   | boot    | 2 | 1 | whether it was up could not be told
boot-port-answers-late | up      | 0 | 1 | the script or telepy is stuck there
boot-no-monitor        | blind   | 0 | 1 | neither seen nor reset
boot-cpu-at-work       | busy    | 0 | 1 | not the boot that gets stuck
boot-no-cpu-answer     | busy    | 0 | 1 | not the boot that gets stuck
boot-speaks-when-seen  | -       | 0 | 0 | all as it should be
reset-then-it-ends     | -       | 1 | 1 | never got to the end (resets of the VM on the way: 1)
p1-silent              | running | 0 | 1 | the script or telepy is stuck there
p1-frozen              | frozen  | 0 | 1 | The whole VM stopped
p1-screen-moves        | running | 0 | 1 | the script or telepy is stuck there
p1-cpu-at-work         | running | 0 | 1 | the script or telepy is stuck there
p1-no-monitor          | unknown | 0 | 1 | could not be told
p1-port-never-told     | unknown | 0 | 1 | could not be told
p1-no-cpu-answer       | unknown | 0 | 1 | could not be told
p1-speaks-when-seen    | -       | 0 | 0 | all as it should be
result-says-wrong      | -       | 0 | 1 | ::error::WRONG: ipv6.log ended with 1
never-a-word           | -       | 0 | 1 | never said a word
'

# 一個情境：在自己的資料夾裡跑 watch.sh 再跑 found.sh，印出「stuck|resets|exit」，found.sh 說的話留在 found.out。
# One scenario: watch.sh, then found.sh, in a folder of its own; prints "stuck|resets|exit" and leaves found.sh's words in found.out.
play() {
    scenario=$1 work=$2
    cd "$work" || exit 2
    mkdir shared
    export GITHUB_ENV=$work/env
    : > "$GITHUB_ENV"
    tick=0 reset_at=
    port=yes       # 遠端桌面埠 / the remote desktop port: yes | no | "until N" (answers up to step N) | "from N"
    monitor=alive  # QEMU 的 monitor：alive | dead
    screen=moving  # 兩張畫面：moving（不一樣）| still（一樣）/ the two pictures: differ | the same
    cpu=idle       # idle（每顆都 HLT）| busy（有一顆在做事）| mute（問不到）/ every CPU halted | one at work | no answer to that question
    say() { echo "2026 $1" >> shared/progress.log; }
    # 第一段照常：第 60 格開始說話，第 95 格去重開機，part1 裡寫著到那時說了幾行。
    # Part one as it should be: it speaks from step 60 and goes for its restart at step 95, with the lines said by then in part1.
    part_one() {
        case $tick in
            60) say "part one"; say "the runtime" ;;
            62) say "telepy.exe --version"; say "telepy-carrier.exe --version" ;;
            78) say "ipv6.log: all as it should be" ;;
            94) say "ipv6-everything.log: all as it should be" ;;
        esac
    }
    restart() { say "restarting"; wc -l < shared/progress.log | tr -d ' ' > shared/part1; }
    after_reset() { [ -n "$reset_at" ] && [ "$tick" = $((reset_at + $1)) ]; }
    events() {
        case $scenario in
            normal) part_one; case $tick in 95) restart ;; 110) say "part two" ;; 125) say "no-ipv6.log: all as it should be" ;; 135) say "done"; echo ok > shared/result ;; esac ;;
            # 第一段有一段九分鐘的沉默（不到十分鐘），而且 part1 比它那一行早一格到：沉默不能算到重開機之後去。
            # Nine silent minutes in part one (under ten), and part1 one step before the line it counts: that silence is not counted as one after the restart.
            slow-part-one) case $tick in 60) say "part one" ;; 115) echo 2 > shared/part1 ;; 116) say "restarting" ;; 130) say "part two" ;; 140) say "done"; echo ok > shared/result ;; esac ;;
            boot-reset-ok) part_one; port="until 95"; [ "$tick" = 95 ] && restart
                if after_reset 8; then say "part two"; port=yes; fi
                if after_reset 20; then say "done"; echo ok > shared/result; fi ;;
            boot-forever) part_one; port="until 95"; [ "$tick" = 95 ] && restart ;;
            up-silent) part_one; [ "$tick" = 95 ] && restart ;;
            spoke-then-silent) part_one; port="until 95"; case $tick in 95) restart ;; 110) say "part two" ;; esac ;;
            # 重開機前最後一次沒送到共用資料夾：part1 和第二段的第一句話一起到。/ The last copy before the restart never reached the shared folder: part1 and part two's first line arrive together.
            share-failed) part_one; port="until 95"; if [ "$tick" = 110 ]; then restart; say "part two"; fi ;;
            # part1 比它那一行早一格到。/ part1 arrives one step before the line it counts.
            part1-before-its-line) part_one; port="until 95"; case $tick in 95) echo 7 > shared/part1 ;; 96) say "restarting" ;; esac ;;
            # part1 先到了一半（數字還沒寫完、沒有換行）。/ part1 arrives half written first (its number not complete, no line end).
            part1-half-written) part_one; port="until 95"; case $tick in 95) say "restarting"; printf 1 > shared/part1 ;; 96) echo 7 > shared/part1 ;; esac ;;
            # 重開機前的最後一行在重置之後才送到：那不是重開機之後說的話。/ The last line from before the restart arrives after a reset: it was not said after the restart.
            late-line-after-reset) part_one; port="until 95"; [ "$tick" = 95 ] && echo 7 > shared/part1
                if after_reset 5 && [ ! -f "$work/said-late" ]; then : > "$work/said-late"; say "restarting"; fi ;;
            boot-port-never-told) part_one; port=no; [ "$tick" = 95 ] && restart ;;
            # 第一句話的時候那個埠還沒通，重開機之後通了：通了就是開著。/ The port did not answer at the first word and does after the restart: answering means up.
            boot-port-answers-late) part_one; port="from 96"; [ "$tick" = 95 ] && restart ;;
            boot-cpu-at-work) part_one; port="until 95"; cpu=busy; [ "$tick" = 95 ] && restart ;;
            boot-no-cpu-answer) part_one; port="until 95"; cpu=mute; [ "$tick" = 95 ] && restart ;;
            # 八分鐘沒消息，正在看它的時候第二段說話了，之後照常做完：不重置。/ Eight silent minutes, and part two speaks while it is being looked at, then goes on to its end: no reset.
            boot-speaks-when-seen) part_one; port="until 95"; case $tick in 95) restart ;; 144) say "part two" ;; 150) say "done"; echo ok > shared/result ;; esac ;;
            boot-no-monitor) part_one; port="until 95"; if [ "$tick" = 95 ]; then restart; monitor=dead; fi ;;
            reset-then-it-ends) part_one; port="until 95"; [ "$tick" = 95 ] && restart
                if after_reset 8; then say "part two"; port=yes; fi ;;
            p1-silent) [ "$tick" = 60 ] && say "part one" ;;
            p1-frozen) port="until 62"; screen=still; [ "$tick" = 60 ] && say "part one" ;;
            p1-screen-moves) port="until 62"; [ "$tick" = 60 ] && say "part one" ;;
            p1-cpu-at-work) port="until 62"; screen=still; cpu=busy; [ "$tick" = 60 ] && say "part one" ;;
            p1-no-monitor) port="until 62"; monitor=dead; [ "$tick" = 60 ] && say "part one" ;;
            p1-port-never-told) port=no; screen=still; [ "$tick" = 60 ] && say "part one" ;;
            p1-no-cpu-answer) port="until 62"; screen=still; cpu=mute; [ "$tick" = 60 ] && say "part one" ;;
            # 十分鐘沒消息，取樣的七十秒裡它又說話了，之後照常做完。/ Ten silent minutes, it speaks again within the seventy seconds of sampling, and goes on to its end.
            p1-speaks-when-seen) port="until 62"; screen=still; case $tick in 60) say "part one" ;; 124) say "ipv6.log: all as it should be" ;; 130) restart ;; 140) say "part two" ;; 150) say "done"; echo ok > shared/result ;; esac ;;
            result-says-wrong) part_one; case $tick in 95) restart ;; 110) say "part two" ;; 120) say "done"; echo "WRONG: ipv6.log ended with 1" > shared/result ;; esac ;;
            never-a-word) : ;;
            *) echo "no such scenario: $scenario" >&2; exit 2 ;;
        esac
        return 0
    }
    answers() { case $port in yes) return 0 ;; no) return 1 ;; from*) [ "$tick" -ge "${port#from }" ] ;; *) [ "$tick" -le "${port#until }" ] ;; esac; }
    # docker：watch.sh 用到的那幾種叫法。monitor 的那一種在管線裡跑（子 shell），所以重置的時刻記在檔案裡。
    # docker, as watch.sh calls it. The monitor's call runs in a pipeline (a subshell), so the moment of a reset is kept in a file.
    docker() {
        case $1 in
            logs) echo "Guest: 172.30.0.2 (Windows)" ;;
            inspect) if [ "$scenario" = reset-then-it-ends ] && [ -n "$reset_at" ] && [ "$tick" -gt $((reset_at + 30)) ]; then echo false; else echo true; fi ;;
            exec)
                if [ "$2" = -e ]; then
                    # 問不到的時候 docker 和 nc 會把錯誤訊息印出來（watch.sh 把兩條輸出併在一起）。/ With no answer docker and nc print an error (watch.sh reads both streams as one).
                    if [ "$monitor" = dead ]; then echo "nc: unix connect failed: No such file or directory" >&2; return 1; fi
                    cmd=${3#CMD=}
                    case $cmd in
                        "info status") echo "VM status: running" ;;
                        "info cpus") printf 'CPU #%s\n' 0 1 2 3 ;;
                        "info registers -a") case $cpu in busy) printf 'CPU#%s ... SMM=0 HLT=1\n' 0 2 3; echo "CPU#1 ... SMM=0 HLT=0" ;; idle) printf 'CPU#%s ... SMM=0 HLT=1\n' 0 1 2 3 ;; esac ;;
                        screendump*) if [ "$screen" = still ]; then echo picture > "${cmd#screendump /}"; else echo "picture at $tick" > "${cmd#screendump /}"; fi ;;
                        system_reset) echo "$tick" > "$work/reset_at" ;;
                    esac
                    return 0
                fi
                case $5 in *"nc -z"*) answers; return $? ;; esac ;;
        esac
        return 0
    }
    sleep() { tick=$((tick + 1)); if [ -f "$work/reset_at" ]; then reset_at=$(cat "$work/reset_at"); fi; events; }
    sudo() { return 1; }
    # shellcheck source=/dev/null
    ( source "$here/watch.sh" ) > "$work/watch.out" 2>&1 || { echo "watch.sh ended with $? (see $work/watch.out)"; return; }
    stuck='' resets='' tells=''
    while IFS='=' read -r key value; do case $key in stuck) stuck=$value ;; resets) resets=$value ;; tells) tells=$value ;; esac; done < "$GITHUB_ENV"
    export stuck resets tells
    # shellcheck source=/dev/null
    ( source "$here/found.sh" ) > "$work/found.out" 2>&1
    echo "${stuck:--}|$resets|$?"
}

tmp=$(mktemp -d) || exit 2
trap 'rm -rf "$tmp"' EXIT
bad=0 rows=0
while IFS='|' read -r name stuck resets code words; do
    name=$(echo $name) stuck=$(echo $stuck) resets=$(echo $resets) code=$(echo $code) words=$(echo "$words" | sed 's/^ *//; s/ *$//')
    [ -n "$name" ] || continue
    [ -z "${1:-}" ] || [ "$1" = "$name" ] || continue
    rows=$((rows + 1))
    mkdir "$tmp/$name"
    got=$( (play "$name" "$tmp/$name") )
    if [ "$got" != "$stuck|$resets|$code" ]; then
        bad=$((bad + 1)); echo "FAIL  $name: stuck|resets|exit is $got, not $stuck|$resets|$code"
    elif ! grep -qF -- "$words" "$tmp/$name/found.out"; then
        bad=$((bad + 1)); echo "FAIL  $name: found.sh does not say '$words'"; sed 's/^/      /' "$tmp/$name/found.out"
    else
        echo "ok    $name"
    fi
    if [ -n "${1:-}" ]; then sed 's/^/      /' "$tmp/$name/watch.out" "$tmp/$name/found.out"; fi
done <<EOF
$table
EOF
[ "$rows" -gt 0 ] || { echo "no such row: ${1:-}"; exit 2; }
[ "$bad" = 0 ] || { echo "$bad of $rows wrong"; exit 1; }
echo "$rows rows, all as they should be"
