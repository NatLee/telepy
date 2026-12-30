#!/usr/bin/env bash
# Windows lab 的 `clean` job：VM 開起來之後，等 Windows 把兩段做完，把它說的話印出來；沉默的時候先分清楚是哪一種再決定怎麼辦
# （.claude/rules/windows-lab.md）。結論寫進 $GITHUB_ENV（resets、stuck、tells、held），found.sh 照它說話。
# 每一種情況在 watch.test.sh 裡各跑一遍（假的 Windows 和 QEMU），scripts/check 會跑它：改這個檔之後先跑那個。
#
# The Windows lab's `clean` job: once the VM is started, wait for Windows to do its two parts and print what it says; when it is
# silent, tell which kind of silence it is before doing anything about it (.claude/rules/windows-lab.md). The verdict goes into
# $GITHUB_ENV (resets, stuck, tells, held) and found.sh words it.
# watch.test.sh runs every case once (a Windows and a QEMU played by functions), and scripts/check runs that: run it after a change here.
set -e -o pipefail
# QEMU 的 monitor：一行指令，回它的答覆。/ QEMU's monitor: one command, its answer.
mon() { docker exec -e CMD="$1" windows sh -c 'printf "%s\n" "$CMD" | nc -q 1 -w 3 -U /run/shm/monitor.sock' 2>&1 | tr -d '\r' | sed 's/\x1b\[[0-9;]*[a-zA-Z]//g' | grep -v '^QEMU\|^(qemu)' || true; }
# Windows 開起來了沒有：它的遠端桌面埠有沒有人接。卡在開機的 Windows 還沒走到那裡；開起來了卻不說話的，是腳本或 telepy 的事。
# Whether Windows is up: whether its remote desktop port answers. A Windows stuck in its boot has not got that far; one that is up
# and says nothing is the script's or telepy's affair.
up() { ip=$(docker logs windows 2>&1 | grep -o 'Guest: [0-9.]*' | tail -1 | cut -d' ' -f2); [ -n "$ip" ] && docker exec windows sh -c "nc -z -w 3 $ip 3389" > /dev/null 2>&1; }
# 每顆 CPU 是不是閒著（HLT）：一次問完，總數也從同一個答覆數，問不到就是 0 顆裡的 0 顆，不會變成「4 顆裡 0 顆閒著」。
# Whether each CPU is idle (HLT): asked once, and the total is counted from the same answer, so no answer is 0 of 0 and never "0 of 4 idle".
cpus_now() { reg=$(mon "info registers -a"); cpus=$(printf '%s\n' "$reg" | grep -c "HLT=" || true); idle=$(printf '%s\n' "$reg" | grep -c "HLT=1" || true); echo "CPUs idle: $idle of $cpus"; }
# 哪幾顆 CPU 被擋在自己的中斷外面：停著（HLT）、有中斷等著、而它的優先權門檻（TPR）高到一個都收不到。停著的 CPU 只有中斷叫得醒，
# 所以這一顆不會再動，Windows 等它等不到。卡住的開機量到的就是這個樣子（AMD 的 runner 上，.claude/rules/windows-lab.md）：
# 其他 CPU 照常被時鐘叫醒，取樣時偶爾看得到它們在做事，所以「每顆都閒著」認不準，這個才認得準。
# 暫存器和 local APIC 是兩次問的，所以問完 APIC 再問一次暫存器：前後都停著才算。答覆不是那顆 CPU 的、讀不懂的，都不算。
# 看的是 TPR 不是 PPR：PPR 在處理中斷的時候也會高，那是在做事，不是被擋著。用剛才那次 cpus_now 的答覆。
# Which CPUs are shut off from their own interrupts: halted, with interrupts waiting, and a priority threshold (TPR) above every one
# of them. Only an interrupt wakes a halted CPU, so that one never runs again and Windows waits for it in vain. This is what a boot
# that got stuck was measured to be (on AMD runners, .claude/rules/windows-lab.md): the other CPUs go on being woken by the clock,
# and a sample catches one at work now and then, so "every CPU idle" misses some and this does not.
# The registers and the local APIC are two questions, so the registers are asked again after the APIC: halted before and after, or
# it does not count. Nor does an answer that is another CPU's or can't be read. TPR and not PPR: PPR is high while an interrupt is
# being served as well, which is a CPU at work and not one shut off. Reads cpus_now's last answer.
halted() { printf '%s\n' "$1" | awk '/^CPU#/ { c = substr($1, 5); if (c !~ /^[0-9]+$/) c = "" } /HLT=1/ && c != "" { print c }'; }
held_now() {
  held=
  for c in $(halted "$reg"); do
    # 等著的中斷裡最高的那個和 TPR；QEMU 在 level-triggered 的後面加「(level)」。/ The highest waiting interrupt and TPR; QEMU writes "(level)" after a level-triggered one.
    waits=$(mon "info lapic $c" | awk -v c="$c" '
      /^dumping local APIC state for CPU/ { named = ($NF == c); next }
      !named { next }
      $1 == "IRR" && !irr { irr = 1; top = -1; for (i = 2; i <= NF; i++) { v = $i; sub(/\(level\)$/, "", v); if (v ~ /^[0-9]+$/ && v + 0 > top) top = v + 0 } }
      $1 == "APR" && $3 == "TPR" && $4 ~ /^0x[0-9a-fA-F][0-9a-fA-F]$/ && !tpr { tpr = $4 }
      END { if (irr && top >= 0 && tpr) print top, tpr }')
    if [ -n "$waits" ] && [ $((${waits% *} / 16)) -le $((${waits#* } / 16)) ]; then
      held="$held $c"; echo "CPU $c: halted, interrupts waiting (highest ${waits% *}) behind its threshold ${waits#* }"
    fi
  done
  if [ -n "$held" ]; then
    still=$(both "$held" "$(echo $(halted "$(mon "info registers -a")"))")
    if [ "$still" != "$(echo $held)" ]; then echo "not halted any more a moment later: CPU $held, of which halted still: ${still:-none}"; fi
    held=$still
  fi
}
# 兩次都在裡面的那幾顆。/ The CPUs in both lists.
both() { out=; for c in $1; do case " $2 " in *" $c "*) out="$out $c" ;; esac; done; echo $out; }
# 一次取樣：CPU 閒不閒、哪幾顆被擋著；shut 留下每次取樣都被擋著的。/ One sample: idle or not, which are shut off; shut keeps those shut off in every sample.
sample() { cpus_now; held_now; if [ "$1" = 1 ]; then shut=$(echo $held); else shut=$(both "$shut" "$held"); fi; }
# 看的這段時間裡它又說話了沒有。/ Whether it has spoken again while it was being looked at.
spoke_again() { [ "$(wc -l < shared/progress.log)" -gt "$seen" ]; }
seen=0
quiet=0
resets=0
tells=
stuck=
shut=
# 重開機（或重置）那一刻它說到第幾行：之後有沒有再說話，看的是這個。重開機的那一次是 Windows 自己寫在 part1 裡的。
# How many lines it had said when it was restarted (or reset): whether it has spoken since is read from this. For the restart, Windows
# writes it into part1 itself.
mark=
# 最多 80 分鐘（量到的是 25 到 35）。/ 80 minutes at most (25 to 35 measured).
for i in $(seq 1 480); do
  sleep 10
  n=0; if [ -f shared/progress.log ]; then n=$(wc -l < shared/progress.log); fi
  if [ "$n" -gt "$seen" ]; then tail -n +$((seen + 1)) shared/progress.log; seen=$n; quiet=0; else quiet=$((quiet + 1)); fi
  # 它說了第一句話 = 這時一定是開著的：那個埠這時接得通，之後它不通才說明得了什麼。/ Its first word means it is up for sure: the port has to answer now, or its silence later tells nothing.
  if [ "$seen" -gt 0 ] && [ -z "$tells" ]; then if up; then tells=yes; else tells=no; echo "::warning::Windows is up and its remote desktop port does not answer: a silence of that port later tells nothing here"; fi; fi
  if [ -f shared/result ]; then break; fi
  # part1 整行到了才讀（Windows 寫的是數字加換行）。/ part1 is read once its whole line is there (Windows writes the number and a line end).
  if [ -z "$mark" ] && [ -s shared/part1 ] && [ "$(wc -l < shared/part1)" -gt 0 ]; then m=$(tr -dc 0-9 < shared/part1); if [ -n "$m" ]; then mark=$m; quiet=0; fi; fi
  if [ ! -f shared/progress.log ] && [ "$i" -gt 240 ]; then echo "nothing heard from Windows after 40 minutes"; break; fi
  # 重開機之後八分鐘沒有消息（第二段量到最長的一段沉默不到兩分鐘）。先分清楚是哪一種：
  #   重開之後說過話了，或遠端桌面埠接得通 = Windows 開起來了，是腳本或 telepy 卡住：這是要查的，不重置，照失敗收場，磁碟上的紀錄下一步會讀出來。
  #   重開之後一句話都沒說、那個埠也不通 = 卡在自己的開機：這台 VM 的事，不是 telepy 的（每一顆 CPU 都閒著等一個沒有來的事件；沒跑過 telepy
  #   的 Windows 也會，.claude/rules/windows-lab.md）。留下畫面，重置這台 VM 再等；phase.ps1 從第二段的開頭重做。
  #   三次取樣都有一顆 CPU 被擋在自己的中斷外面（held_now）= 就是那種卡住，不管別顆 CPU 有沒有被看到在做事；Windows 已經說過話或那個埠
  #   接得通的時候它一樣是這台 VM 的事，但第二段做到一半不重置，照失敗收場，再跑一次。
  # Eight minutes without a word after the restart (the longest silence measured in part two is under two). First which of the two it is:
  #   it has spoken since the restart, or its remote desktop port answers = Windows is up, and the script or telepy is stuck: that is to be
  #   looked into, so no reset; the job fails, and the next step reads what is on the disk.
  #   not a word since the restart and that port closed = stuck in its own boot: this VM's affair, not telepy's (every CPU idle, waiting for
  #   something that never comes; a Windows that never ran telepy does it too, .claude/rules/windows-lab.md). The screen is kept, the VM is
  #   reset, and the wait goes on; phase.ps1 does part two again from its beginning.
  #   a CPU shut off from its own interrupts in all three samples (held_now) = that very thing, whether or not another CPU was seen at
  #   work; when Windows has already spoken or that port answers it is the VM's affair all the same, but part two is not reset half way:
  #   the job fails and is to be run again.
  if [ -n "$mark" ] && [ "$quiet" -ge 48 ]; then
    echo "=== nothing for 8 minutes after: $(tail -1 shared/progress.log)"
    status=$(mon "info status"); echo "$status"
    mon "screendump /shared/stuck-$((resets + 1)).ppm" > /dev/null
    busy=0; for turn in 1 2 3; do sample "$turn"; if [ "$cpus" = 0 ] || [ "$idle" != "$cpus" ]; then busy=1; fi; sleep 3; done
    if spoke_again; then echo "it spoke again while it was looked at: waiting on"; continue; fi
    # QEMU 說這台 VM 沒有在跑（被暫停、磁碟寫不進去、當機）：從這裡看不出 Windows 怎麼了，也不是重置救得回來的。
    # QEMU says the VM is not running (paused, its disk can't be written, a crash): nothing of Windows shows from here, and a reset does not mend it.
    case $status in *"VM status: running"*|"") ;; *"VM status:"*) stuck=paused; echo "QEMU says the VM is not running: neither Windows's silence nor its CPUs tell anything"; break ;; esac
    if [ -n "$shut" ]; then echo "CPU $shut is shut off from its interrupts in all three samples: it will not run again, and Windows waits for it"; fi
    if [ "$seen" -gt "$mark" ]; then if [ -n "$shut" ]; then stuck=held; else stuck=up; echo "Windows has spoken since its restart and says nothing more: not its boot"; fi; break; fi
    if up; then if [ -n "$shut" ]; then stuck=held; else stuck=up; echo "Windows is up (its remote desktop port answers) and says nothing: not its boot"; fi; break; fi
    # 問不到 QEMU（答覆裡沒有它的狀態）= 看不到也重置不了：不假裝重置過。/ No answer from QEMU (its status is not in the reply) = nothing to be seen and nothing to reset: a reset is not pretended.
    case $status in *"VM status"*) ;; *) stuck=blind; echo "QEMU's monitor does not answer: the VM can be neither seen nor reset from here"; break ;; esac
    # 沒有哪顆 CPU 被擋著的話，看它們閒不閒：有 CPU 在做事就不是卡住的開機，不重置，也不說是 VM 的事。
    # With no CPU shut off, whether they are idle decides: with a CPU at work it is not a boot that got stuck, so no reset, and it is not called the VM's.
    if [ -z "$shut" ] && { [ "$busy" = 1 ] || [ "$cpus" = 0 ]; }; then stuck=busy; echo "not a word, its port silent, and its CPUs are not all idle: not the boot that gets stuck"; break; fi
    if [ "$resets" -ge 2 ]; then stuck=boot; echo "reset twice already: giving up"; break; fi
    resets=$((resets + 1))
    if [ -n "$shut" ]; then why="CPU $shut is halted with interrupts waiting that its priority threshold keeps out, so it never runs again: the boot that gets stuck, which is the VM's (the runner's KVM) and not telepy's"
    elif [ "$tells" = yes ]; then why="it has not come up (not a word, its remote desktop port does not answer, every CPU idle): taken for a boot that got stuck, which is the VM's and not telepy's"; else why="it has not said a word, and whether it is up can't be told here"; fi
    echo "::warning::Windows said nothing for eight minutes after its restart; $why. The VM is reset (reset $resets of 2)."
    mon "system_reset"; quiet=0; if [ "$seen" -gt "$mark" ]; then mark=$seen; fi
  fi
  # 重開機之前也一樣盯著：第一段說了話之後十分鐘沒有下文（量到最長的一段是四分鐘），不等到八十分鐘。這時不重置（第一段做到一半的網路設定
  # 會留在那台 Windows 上，重做的結果不能信），照失敗收場，但先分清楚是哪一種，隔一分多鐘拍兩張畫面：
  #   那個埠接得通、畫面變了（工作列的時鐘在走）、或有 CPU 在做事 = Windows 沒有停，是腳本或 telepy 沒有下文：這是要查的。
  #   兩張一模一樣、每次取樣每一顆 CPU 都閒著、原本接得通的那個埠不通了 = 整台 VM 停住，連它自己的時鐘都停：這台 VM 的事
  #   （和卡在開機是同一種樣子，.claude/rules/windows-lab.md），再跑一次。
  #   看不出來（拍不到畫面、問不到 QEMU、那個埠從來沒通過）= 照實說看不出來，不猜。
  #   每次取樣都有一顆 CPU 被擋在自己的中斷外面 = 這台 VM 的事，不管別的看起來怎樣，再跑一次。
  # Before the restart it is watched as well: ten minutes without a word once part one has spoken (the longest silence measured is four), not
  # eighty. No reset here (the network settings part one was in the middle of stay on that Windows, so a second go could not be believed):
  # the job fails, but first which it is, from two pictures of the screen over a minute apart:
  #   that port answers, the screen changed (the clock in the taskbar moves) or a CPU is at work = Windows has not stopped, and the script
  #   or telepy says nothing: that is to be looked into.
  #   the two pictures the same, every CPU idle in every sample and the port that answered before now silent = the whole VM has stopped,
  #   its own clock too: this VM's affair (it looks as a boot that got stuck does, .claude/rules/windows-lab.md); run it again.
  #   not to be told (no picture, no answer from QEMU, a port that never answered) = said so, not guessed.
  #   a CPU shut off from its own interrupts in every sample = this VM's affair whatever else shows; run it again.
  if [ -z "$mark" ] && [ "$seen" -gt 0 ] && [ "$quiet" -ge 60 ]; then
    echo "=== nothing for 10 minutes after: $(tail -1 shared/progress.log)"
    mon "info status"
    mon "screendump /shared/stuck-a.ppm" > /dev/null
    busy=0; blind=0
    for turn in 1 2 3 4 5 6 7; do
      sample "$turn"
      if [ "$cpus" = 0 ]; then blind=1; elif [ "$idle" != "$cpus" ]; then busy=1; fi
      sleep 10
    done
    mon "screendump /shared/stuck-b.ppm" > /dev/null
    if [ ! -s shared/stuck-a.ppm ] || [ ! -s shared/stuck-b.ppm ]; then screen=unseen; echo "no two pictures of its screen could be taken"
    elif cmp -s shared/stuck-a.ppm shared/stuck-b.ppm; then screen=same; echo "its screen has not changed in over a minute, the clock on it neither"
    else screen=changed; echo "its screen changed in over a minute"; fi
    if up; then port=yes; echo "its remote desktop port answers"; else port=no; echo "its remote desktop port does not answer"; fi
    if spoke_again; then echo "it spoke again while it was looked at: waiting on"; continue; fi
    if [ -n "$shut" ]; then stuck=held; echo "CPU $shut is shut off from its interrupts in all seven samples: it will not run again, and Windows waits for it"
    elif [ "$port" = yes ] || [ "$screen" = changed ] || [ "$busy" = 1 ]; then stuck=running
    elif [ "$screen" = same ] && [ "$blind" = 0 ] && [ "$tells" = yes ]; then stuck=frozen
    else stuck=unknown; fi
    break
  fi
  if [ $((i % 30)) = 0 ]; then echo "--- $((i / 6)) min"; docker logs --tail 2 windows 2>&1 | cut -c1-200 || true; fi
  if ! docker inspect -f '{{.State.Running}}' windows 2>/dev/null | grep -q true; then echo "the container ended"; break; fi
done
{ echo "resets=$resets"; echo "stuck=$stuck"; echo "tells=$tells"; echo "held=$shut"; } >> "$GITHUB_ENV"
docker logs windows > shared/docker.log 2>&1 || true
# 沒做完的話，先留一張它螢幕上的畫面（QEMU 的 monitor），再關機。/ Not at its end: what is on its screen is kept first (QEMU's monitor), then it is shut down.
if [ ! -f shared/result ]; then docker exec windows sh -c "echo 'screendump /shared/screen.ppm' | nc -q 1 -w 3 -U /run/shm/monitor.sock || echo 'screendump /shared/screen.ppm' | nc -q 1 -w 3 localhost 7100" > /dev/null 2>&1 || true; fi
docker stop -t 120 windows || true
