#!/usr/bin/env bash
# Windows lab 的 `clean` job 的最後一步：Windows 沒做完的話讀它的磁碟，印出它寫的東西，然後照 watch.sh 的結論（resets、stuck、tells、held）
# 說是哪一種。每一句話對應哪一種情況，watch.test.sh 裡有。
#
# The last step of the Windows lab's `clean` job: when Windows did not get to its end its disk is read, what it wrote is printed, and
# the kind of end it was is said from watch.sh's verdict (resets, stuck, tells, held). Which sentence goes with which case: watch.test.sh.
set -e -o pipefail
# 沒有檔案的話迴圈就不跑，不會把 * 當成檔名去讀。/ With no file a loop does not run: a * is never read as a file's name.
shopt -s nullglob
if [ ! -f shared/result ]; then
  # Windows 沒把話送出來：直接讀它的磁碟，看它自己記到哪裡。/ Windows did not get its word out: its disk is read for how far its own notes go.
  loop=$(sudo losetup -fP --show win/data.img 2>/dev/null || true)
  if [ -n "$loop" ]; then
    sudo mkdir -p /mnt/w
    for part in "${loop}p3" "${loop}p4" "${loop}p2"; do
      sudo mount -t ntfs3 -o ro "$part" /mnt/w 2>/dev/null || sudo ntfs-3g -o ro "$part" /mnt/w 2>/dev/null || continue
      if [ -d /mnt/w/OEM ]; then
        mkdir -p shared/disk
        sudo cp -r /mnt/w/OEM/out/. shared/disk/ 2>/dev/null || true
        sudo cp /mnt/w/OEM/task.log shared/disk/task.txt 2>/dev/null || true
        sudo chmod -R a+rX shared/disk || true
        sudo umount /mnt/w || true
        break
      fi
      sudo umount /mnt/w || true
    done
    sudo losetup -d "$loop" || true
  fi
  if [ -d shared/disk ]; then for f in shared/disk/*; do echo "=================== $f (read from the disk)"; cat "$f" || true; echo; done; else echo "its disk could not be read either"; fi
fi
for f in shared/*.log; do case $f in */docker.log|*/progress.log) ;; *) echo "=================== $f"; cat "$f" || true; echo ;; esac; done
if [ ! -f shared/result ]; then
  case "${stuck:-}" in
    up) echo "::error::Windows came up after its restart and then said nothing for eight minutes: the script or telepy is stuck there (what it wrote is above, read from its disk)" ;;
    frozen) echo "::error::The whole VM stopped while part one ran: its screen and the clock on it stood still, every CPU idle, its remote desktop port silent. That is the VM's, not telepy's (it looks as a boot that got stuck does). Run the job again." ;;
    running) echo "::error::Windows had not stopped and said nothing for ten minutes while part one ran (the step above says what showed it: its port, its screen or a CPU at work): the script or telepy is stuck there (what it wrote is above, read from its disk, which may lack the last minutes)" ;;
    unknown) echo "::error::Windows said nothing for ten minutes while part one ran, and whether the VM itself had stopped could not be told (the step above says what was missing)" ;;
    busy) echo "::error::Windows said nothing for eight minutes after its restart, its remote desktop port silent, no CPU shut off from its interrupts and its CPUs not all idle (the samples are in the step above): not the boot that gets stuck, so it was not reset and it is not called the VM's. What it was doing is in the last picture of its screen (stuck-*.ppm)" ;;
    paused) echo "::error::Windows said nothing for eight minutes after its restart, and QEMU said the VM was not running (its status is in the step above: paused, an error of its disk, or a crash of Windows that QEMU was told of). What stopped it can't be told from here; the last picture of its screen (stuck-*.ppm) may show it." ;;
    blind) echo "::error::Windows said nothing for eight minutes after its restart and QEMU's monitor did not answer: the VM could be neither seen nor reset" ;;
    held) echo "::error::CPU ${held:-?} of the VM was shut off from its interrupts (halted, interrupts waiting, its priority threshold above every one of them, in every sample: the step above shows it), so Windows could not go on. That is the runner's KVM, which does it now and then on AMD machines: the VM's, not telepy's. Run the job again." ;;
    boot)
      if [ -n "${held:-}" ]; then echo "::error::Windows did not come up after its restart, through $resets reset(s) of the VM (stuck in its boot with CPU $held shut off from its interrupts: the VM's, not telepy's). Run the job again."
      elif [ "${tells:-}" = yes ]; then echo "::error::Windows did not come up after its restart, through $resets reset(s) of the VM (stuck in its boot: the VM's, not telepy's). Run the job again."
      else echo "::error::Windows said nothing after its restart, through $resets reset(s) of the VM; whether it was up could not be told (its remote desktop port did not answer when it was)"; fi ;;
    *)
      if [ ! -f shared/progress.log ]; then echo "::error::Windows never said a word here: not installed in forty minutes, or its script never started or never reached the shared folder (what its disk holds, if anything, is above)"
      else echo "::error::Windows never got to the end (resets of the VM on the way: ${resets:-0})"; fi ;;
  esac
  tail -30 shared/docker.log | cut -c1-300 || true; exit 1
fi
result=$(tr -d '\r' < shared/result)
if [ "$result" != "ok" ]; then echo "::error::$result"; exit 1; fi
if [ "${resets:-0}" -gt 0 ]; then echo "all as it should be, after $resets reset(s) of the VM (the warnings say why)"; else echo "all as it should be"; fi
