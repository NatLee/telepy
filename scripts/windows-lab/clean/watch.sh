#!/usr/bin/env bash
# Windows lab 的 `clean` job：VM 開起來之後，等 Windows 把兩段做完，把它說的話印出來；沉默的時候先分清楚是哪一種再決定怎麼辦
# （.claude/rules/windows-lab.md）。結論寫進 $GITHUB_ENV（resets、stuck、tells），found.sh 照它說話。
# 每一種情況在 watch.test.sh 裡各跑一遍（假的 Windows 和 QEMU），scripts/check 會跑它：改這個檔之後先跑那個。
#
# The Windows lab's `clean` job: once the VM is started, wait for Windows to do its two parts and print what it says; when it is
# silent, tell which kind of silence it is before doing anything about it (.claude/rules/windows-lab.md). The verdict goes into
# $GITHUB_ENV (resets, stuck, tells) and found.sh words it.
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
# 看的這段時間裡它又說話了沒有。/ Whether it has spoken again while it was being looked at.
spoke_again() { [ "$(wc -l < shared/progress.log)" -gt "$seen" ]; }
seen=0
quiet=0
resets=0
tells=
stuck=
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
  # Eight minutes without a word after the restart (the longest silence measured in part two is under two). First which of the two it is:
  #   it has spoken since the restart, or its remote desktop port answers = Windows is up, and the script or telepy is stuck: that is to be
  #   looked into, so no reset; the job fails, and the next step reads what is on the disk.
  #   not a word since the restart and that port closed = stuck in its own boot: this VM's affair, not telepy's (every CPU idle, waiting for
  #   something that never comes; a Windows that never ran telepy does it too, .claude/rules/windows-lab.md). The screen is kept, the VM is
  #   reset, and the wait goes on; phase.ps1 does part two again from its beginning.
  if [ -n "$mark" ] && [ "$quiet" -ge 48 ]; then
    echo "=== nothing for 8 minutes after: $(tail -1 shared/progress.log)"
    status=$(mon "info status"); echo "$status"
    mon "screendump /shared/stuck-$((resets + 1)).ppm" > /dev/null
    busy=0; for sample in 1 2 3; do cpus_now; if [ "$idle" != "$cpus" ]; then busy=1; fi; sleep 3; done
    if spoke_again; then echo "it spoke again while it was looked at: waiting on"; continue; fi
    if [ "$seen" -gt "$mark" ]; then stuck=up; echo "Windows has spoken since its restart and says nothing more: not its boot"; break; fi
    if up; then stuck=up; echo "Windows is up (its remote desktop port answers) and says nothing: not its boot"; break; fi
    # 問不到 QEMU（答覆裡沒有它的狀態）= 看不到也重置不了：不假裝重置過。/ No answer from QEMU (its status is not in the reply) = nothing to be seen and nothing to reset: a reset is not pretended.
    case $status in *"VM status"*) ;; *) stuck=blind; echo "QEMU's monitor does not answer: the VM can be neither seen nor reset from here"; break ;; esac
    # 卡住的開機每一顆 CPU 都閒著；有 CPU 在做事就不是那一種，不重置，也不說是 VM 的事。
    # In a boot that got stuck every CPU is idle; with a CPU at work it is not that, so no reset, and it is not called the VM's.
    if [ "$busy" = 1 ] || [ "$cpus" = 0 ]; then stuck=busy; echo "not a word, its port silent, and its CPUs are not all idle: not the boot that gets stuck"; break; fi
    if [ "$resets" -ge 2 ]; then stuck=boot; echo "reset twice already: giving up"; break; fi
    resets=$((resets + 1))
    if [ "$tells" = yes ]; then why="it has not come up (not a word, its remote desktop port does not answer, every CPU idle): taken for a boot that got stuck, which is the VM's and not telepy's"; else why="it has not said a word, and whether it is up can't be told here"; fi
    echo "::warning::Windows said nothing for eight minutes after its restart; $why. The VM is reset (reset $resets of 2)."
    mon "system_reset"; quiet=0; if [ "$seen" -gt "$mark" ]; then mark=$seen; fi
  fi
  # 重開機之前也一樣盯著：第一段說了話之後十分鐘沒有下文（量到最長的一段是四分鐘），不等到八十分鐘。這時不重置（第一段做到一半的網路設定
  # 會留在那台 Windows 上，重做的結果不能信），照失敗收場，但先分清楚是哪一種，隔七十秒拍兩張畫面：
  #   那個埠接得通、畫面變了（工作列的時鐘在走）、或有 CPU 在做事 = Windows 沒有停，是腳本或 telepy 沒有下文：這是要查的。
  #   兩張一模一樣、每次取樣每一顆 CPU 都閒著、原本接得通的那個埠不通了 = 整台 VM 停住，連它自己的時鐘都停：這台 VM 的事
  #   （和卡在開機是同一種樣子，.claude/rules/windows-lab.md），再跑一次。
  #   看不出來（拍不到畫面、問不到 QEMU、那個埠從來沒通過）= 照實說看不出來，不猜。
  # Before the restart it is watched as well: ten minutes without a word once part one has spoken (the longest silence measured is four), not
  # eighty. No reset here (the network settings part one was in the middle of stay on that Windows, so a second go could not be believed):
  # the job fails, but first which it is, from two pictures of the screen seventy seconds apart:
  #   that port answers, the screen changed (the clock in the taskbar moves) or a CPU is at work = Windows has not stopped, and the script
  #   or telepy says nothing: that is to be looked into.
  #   the two pictures the same, every CPU idle in every sample and the port that answered before now silent = the whole VM has stopped,
  #   its own clock too: this VM's affair (it looks as a boot that got stuck does, .claude/rules/windows-lab.md); run it again.
  #   not to be told (no picture, no answer from QEMU, a port that never answered) = said so, not guessed.
  if [ -z "$mark" ] && [ "$seen" -gt 0 ] && [ "$quiet" -ge 60 ]; then
    echo "=== nothing for 10 minutes after: $(tail -1 shared/progress.log)"
    mon "info status"
    mon "screendump /shared/stuck-a.ppm" > /dev/null
    busy=0; blind=0
    for sample in 1 2 3 4 5 6 7; do
      cpus_now
      if [ "$cpus" = 0 ]; then blind=1; elif [ "$idle" != "$cpus" ]; then busy=1; fi
      sleep 10
    done
    mon "screendump /shared/stuck-b.ppm" > /dev/null
    if [ ! -s shared/stuck-a.ppm ] || [ ! -s shared/stuck-b.ppm ]; then screen=unseen; echo "no two pictures of its screen could be taken"
    elif cmp -s shared/stuck-a.ppm shared/stuck-b.ppm; then screen=same; echo "its screen has not changed in seventy seconds, the clock on it neither"
    else screen=changed; echo "its screen changed in seventy seconds"; fi
    if up; then port=yes; echo "its remote desktop port answers"; else port=no; echo "its remote desktop port does not answer"; fi
    if spoke_again; then echo "it spoke again while it was looked at: waiting on"; continue; fi
    if [ "$port" = yes ] || [ "$screen" = changed ] || [ "$busy" = 1 ]; then stuck=running
    elif [ "$screen" = same ] && [ "$blind" = 0 ] && [ "$tells" = yes ]; then stuck=frozen
    else stuck=unknown; fi
    break
  fi
  if [ $((i % 30)) = 0 ]; then echo "--- $((i / 6)) min"; docker logs --tail 2 windows 2>&1 | cut -c1-200 || true; fi
  if ! docker inspect -f '{{.State.Running}}' windows 2>/dev/null | grep -q true; then echo "the container ended"; break; fi
done
{ echo "resets=$resets"; echo "stuck=$stuck"; echo "tells=$tells"; } >> "$GITHUB_ENV"
docker logs windows > shared/docker.log 2>&1 || true
# 沒做完的話，先留一張它螢幕上的畫面（QEMU 的 monitor），再關機。/ Not at its end: what is on its screen is kept first (QEMU's monitor), then it is shut down.
if [ ! -f shared/result ]; then docker exec windows sh -c "echo 'screendump /shared/screen.ppm' | nc -q 1 -w 3 -U /run/shm/monitor.sock || echo 'screendump /shared/screen.ppm' | nc -q 1 -w 3 localhost 7100" > /dev/null 2>&1 || true; fi
docker stop -t 120 windows || true
