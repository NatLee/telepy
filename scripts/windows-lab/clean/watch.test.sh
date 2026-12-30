#!/usr/bin/env bash
# watch.sh 與 found.sh 的每一種情況，一張表跑完：Windows 和 QEMU 由這裡的函式扮演，一個 sleep 就是一格（十秒），所以八十分鐘的等待
# 幾秒就走完。表的每一列：情境、該得出的結論（stuck）、重置了幾次、found.sh 的結束碼、它那句話裡該有的字。
# 這裡守的是「怪對了對象」：Windows 還在走卻沒下文（腳本或 telepy 的事）不能說成 VM 的事，反過來也不行；看不出來就說看不出來。
# VM 實際上長什麼樣子（卡住的開機有一顆 CPU 被擋在自己的中斷外面、整台停住時畫面上的時鐘不走）是在 GitHub 上量的，見
# .claude/rules/windows-lab.md；這裡 QEMU 對 `info lapic` 的答覆就是那時抄下來的樣子。
#
# Every case of watch.sh and found.sh as one table: Windows and QEMU are played by the functions here, and one sleep is one step
# (ten seconds), so an eighty-minute wait takes seconds. A row: the scenario, the verdict it has to come to (stuck), how many
# resets, found.sh's exit code, and words its sentence has to hold.
# What is guarded is who gets the blame: a Windows that goes on and says nothing (the script's or telepy's affair) must not be
# called the VM's, nor the other way round; what can't be told is said to be so.
# What a VM really looks like (a CPU shut off from its own interrupts in a boot that got stuck, the clock on the screen standing
# still when the whole VM stops) was measured on GitHub: .claude/rules/windows-lab.md; QEMU's answer to `info lapic` here is what
# it printed there.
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
boot-held-others-wake  | boot    | 2 | 1 | with CPU 2 shut off from its interrupts
boot-held-reset-ok     | -       | 1 | 0 | all as it should be, after 1 reset
boot-held-never-told   | boot    | 2 | 1 | with CPU 2 shut off from its interrupts
boot-waiting-not-held  | busy    | 0 | 1 | not the boot that gets stuck
boot-serving-not-held  | busy    | 0 | 1 | not the boot that gets stuck
boot-held-once         | busy    | 0 | 1 | not the boot that gets stuck
boot-held-late         | busy    | 0 | 1 | not the boot that gets stuck
boot-held-but-awake    | busy    | 0 | 1 | not the boot that gets stuck
boot-held-wakes-between | boot   | 2 | 1 | stuck in its boot: the VM
boot-cpu-answer-missing-once | busy | 0 | 1 | not the boot that gets stuck
boot-paused            | paused  | 0 | 1 | QEMU said the VM was not running
up-held                | held    | 0 | 1 | CPU 2 of the VM was shut off from its interrupts
up-silent-held         | held    | 0 | 1 | CPU 2 of the VM was shut off from its interrupts
reset-then-it-ends     | -       | 1 | 1 | never got to the end (resets of the VM on the way: 1)
p1-silent              | running | 0 | 1 | the script or telepy is stuck there
p1-frozen              | frozen  | 0 | 1 | The whole VM stopped
p1-screen-moves        | running | 0 | 1 | the script or telepy is stuck there
p1-cpu-at-work         | running | 0 | 1 | the script or telepy is stuck there
p1-no-monitor          | unknown | 0 | 1 | could not be told
p1-port-never-told     | unknown | 0 | 1 | could not be told
p1-no-cpu-answer       | unknown | 0 | 1 | could not be told
p1-speaks-when-seen    | -       | 0 | 0 | all as it should be
p1-held                | held    | 0 | 1 | CPU 2 of the VM was shut off from its interrupts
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
    vm=running     # QEMU 說的狀態 / the status QEMU gives: running | paused
    # idle（每顆都 HLT）| busy（CPU 1 在做事）| busy2（CPU 2 在做事）| wakes2（每逢第二次問，CPU 2 在做事）| mute（問不到）| mute-once（第二次問不到）
    # every CPU halted | CPU 1 at work | CPU 2 at work | CPU 2 at work every second time it is asked | no answer | no answer the second time
    cpu=idle
    # CPU 2 的 local APIC（別顆都沒有中斷等著）/ CPU 2's local APIC (nothing waits on the others):
    #   clear          沒有中斷等著 / nothing waiting
    #   held           47 210 225 等著，TPR 0xf0：一個都收不到（量到的樣子）/ 47 210 225 waiting behind a TPR of 0xf0 (as measured)
    #   waiting        同樣三個等著（225 是 level-triggered），TPR 0xd0：225 收得到 / the same three (225 level-triggered) and a TPR of 0xd0: 225 can be taken
    #   serving        47 等著，TPR 0，正在處理 55 所以 PPR 0x30：在做事，不是被擋著 / 47 waiting, TPR 0, PPR 0x30 because 55 is being served: at work, not shut off
    #   held-once      只有第一次問是 held / held the first time it is asked only
    #   held-late      第一次問不是，之後都是 held / held every time but the first
    apic=clear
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
            # 量到的卡住開機：CPU 2 被擋著，別顆照常被時鐘叫醒，取樣時看到 CPU 1 在做事。照樣是卡住的開機。
            # A stuck boot as measured: CPU 2 shut off, the others woken by the clock as ever, and a sample catches CPU 1 at work. A stuck boot all the same.
            boot-held-others-wake) part_one; port="until 95"; cpu=busy; apic=held; [ "$tick" = 95 ] && restart ;;
            boot-held-reset-ok) part_one; port="until 95"; cpu=busy; apic=held; [ "$tick" = 95 ] && restart
                if [ -n "$reset_at" ]; then apic=clear; cpu=idle; fi
                if after_reset 8; then say "part two"; port=yes; fi
                if after_reset 20; then say "done"; echo ok > shared/result; fi ;;
            # 那個埠從來沒通過，但 CPU 被擋著是看得到的：說得出是 VM 的事。/ The port never answered, but a CPU shut off is seen: it can be called the VM's.
            boot-held-never-told) part_one; port=no; apic=held; [ "$tick" = 95 ] && restart ;;
            # 有中斷等著但收得到（門檻 0）：不是被擋著。/ An interrupt waiting that can be taken (threshold 0): not shut off.
            boot-waiting-not-held) part_one; port="until 95"; cpu=busy; apic=waiting; [ "$tick" = 95 ] && restart ;;
            boot-serving-not-held) part_one; port="until 95"; cpu=busy; apic=serving; [ "$tick" = 95 ] && restart ;;
            # 不是每次取樣都被擋著：只有第一次，或第一次沒有。/ Not shut off in every sample: in the first only, or in all but the first.
            boot-held-once) part_one; port="until 95"; cpu=busy; apic=held-once; [ "$tick" = 95 ] && restart ;;
            boot-held-late) part_one; port="until 95"; cpu=busy; apic=held-late; [ "$tick" = 95 ] && restart ;;
            # 問 APIC 之前停著，問完就在做事了：不算被擋著；其餘取樣每顆都閒著，照原來的規則當成卡住的開機。
            # Halted before its APIC is asked and at work right after: not shut off; every CPU idle in the samples, so the first rule takes it for a stuck boot.
            boot-held-wakes-between) part_one; port="until 95"; cpu=wakes2; apic=held; [ "$tick" = 95 ] && restart ;;
            # 三次取樣裡有一次問不到 CPU：不算「都閒著」。/ No answer about the CPUs in one of three samples: that is not "every CPU idle".
            boot-cpu-answer-missing-once) part_one; port="until 95"; cpu=mute-once; [ "$tick" = 95 ] && restart ;;
            # QEMU 說 VM 被暫停了：CPU 看起來再像卡住的開機也不重置。/ QEMU says the VM is paused: no reset, however much its CPUs look like a stuck boot.
            boot-paused) part_one; port="until 95"; apic=held; if [ "$tick" = 95 ]; then restart; fi; if [ "$tick" -gt 95 ]; then vm=paused; fi ;;
            # 門檻擋著中斷，但那顆 CPU 沒有停，還在做事（例如當機畫面）：它自己會把門檻降回來。/ The threshold keeps interrupts out, but that CPU is not halted and works on (a crash screen, say): it can lower it itself.
            boot-held-but-awake) part_one; port="until 95"; cpu=busy2; apic=held; [ "$tick" = 95 ] && restart ;;
            # 第二段說過話之後有一顆 CPU 被擋著：VM 的事，但做到一半不重置。/ A CPU shut off once part two has spoken: the VM's affair, and no reset half way.
            up-held) part_one; port="until 95"; case $tick in 95) restart ;; 110) say "part two"; apic=held ;; esac ;;
            # 那個埠接得通（Windows 開起來了）但有一顆 CPU 被擋著：不是腳本或 telepy 的事。/ The port answers (Windows is up) with a CPU shut off: not the script's or telepy's affair.
            up-silent-held) part_one; apic=held; [ "$tick" = 95 ] && restart ;;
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
            # 第一段裡有一顆 CPU 被擋著，那個埠還通、畫面還在動：照樣是 VM 的事。/ A CPU shut off in part one while the port answers and the screen moves: the VM's affair all the same.
            p1-held) apic=held; [ "$tick" = 60 ] && say "part one" ;;
            # 十分鐘沒消息，取樣的那一分多鐘裡它又說話了，之後照常做完。/ Ten silent minutes, it speaks again within the minute of sampling, and goes on to its end.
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
                        "info status") echo "VM status: $vm" ;;
                        "info cpus") printf 'CPU #%s\n' 0 1 2 3 ;;
                        "info registers -a")
                            asked=$(($(cat "$work/reg_asked" 2>/dev/null || echo 0) + 1)); echo "$asked" > "$work/reg_asked"
                            if [ "$cpu" = mute ] || { [ "$cpu" = mute-once ] && [ "$asked" = 2 ]; }; then return 0; fi
                            for c in 0 1 2 3; do
                                halted=1; case $cpu:$c in busy:1|busy2:2) halted=0 ;; wakes2:2) halted=$((asked % 2)) ;; esac
                                printf 'CPU#%s\nRIP=fffff801964a950f RFL=00040286 [--S--P-] CPL=0 II=0 A20=1 SMM=0 HLT=%s\n' "$c" "$halted"
                            done ;;
                        "info lapic "*)
                            c=${cmd#info lapic }; served="(none)"; waiting="(none)"; tpr=00; ppr=00
                            if [ "$c" = 2 ]; then
                                asked=$(($(cat "$work/apic_asked" 2>/dev/null || echo 0) + 1)); echo "$asked" > "$work/apic_asked"
                                look=$apic
                                case $apic:$asked in held-once:1) look=held ;; held-late:1) look=clear ;; held-late:*) look=held ;; esac
                                case $look in
                                    held) waiting="47 210 225"; tpr=f0; ppr=f0 ;;
                                    waiting) waiting="47 210 225(level)"; tpr=d0; ppr=d0 ;;
                                    serving) served="55"; waiting="47"; ppr=30 ;;
                                esac
                            fi
                            printf 'dumping local APIC state for CPU %s \n\nLVT0\t 0x000100d8 active-hi edge  masked                      Fixed  (vec 216)\nLVTT\t 0x000300fd active-hi edge  masked         periodic     Fixed  (vec 253)\nTimer\t DCR=0xa (divide by 128) initial_count = 0 current_count = 0\nICR\t 0x0004002f physical edge de-assert self\nISR\t %s \nIRR\t %s \n\nAPR 0x00 TPR 0x%s DFR 0x0f LDR 0x04 PPR 0x%s\n' "$c" "$served" "$waiting" "$tpr" "$ppr" ;;
                        screendump*) if [ "$screen" = still ]; then echo picture > "${cmd#screendump /}"; else echo "picture at $tick" > "${cmd#screendump /}"; fi ;;
                        system_reset) echo "$tick" > "$work/reset_at"; echo "$tick" >> "$work/resets_sent" ;;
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
    stuck='' resets='' tells='' held=''
    while IFS='=' read -r key value; do case $key in stuck) stuck=$value ;; resets) resets=$value ;; tells) tells=$value ;; held) held=$value ;; esac; done < "$GITHUB_ENV"
    export stuck resets tells held
    # shellcheck source=/dev/null
    ( source "$here/found.sh" ) > "$work/found.out" 2>&1
    code=$?
    # 說重置了幾次，就真的送了幾次指令。/ As many reset commands were sent as resets are reported.
    sent=0; if [ -f "$work/resets_sent" ]; then sent=$(wc -l < "$work/resets_sent" | tr -d ' '); fi
    if [ "$sent" != "$resets" ]; then echo "$resets resets reported and $sent reset commands sent"; return; fi
    echo "${stuck:--}|$resets|$code"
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
