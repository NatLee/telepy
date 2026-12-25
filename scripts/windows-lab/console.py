"""一個程式在真的 Windows 主控台（ConPTY，不經 SSH）裡跑，問到什麼就照給的答案打字：坐在電腦前的人。
用法：python console.py <log> '<看到這段文字>::<打這個再按 Enter>'… -- <程式> <參數…>（要 pywinpty）。
答案照順序各用一次；比對時不看空白（主控台會把長行折開）。印出 `exit=<結束碼> asked=<回答了幾題>`，畫面文字寫進 <log>。
最多等 240 秒（環境變數 CONSOLE_LIMIT 可以改）。

A program run in a real Windows console (ConPTY, no SSH), with the given answers typed when it asks: a person at the PC.
Usage: python console.py <log> '<text seen>::<typed, then Enter>'… -- <program> <arguments…> (needs pywinpty).
Each answer is used once, in order; spaces are ignored when comparing (a console wraps long lines). Prints
`exit=<exit code> asked=<questions answered>` and writes what the screen showed to <log>. It waits 240 s at most
(the environment variable CONSOLE_LIMIT changes that)."""

import os
import re
import sys
import threading
import time

from winpty import PtyProcess

LIMIT = int(os.environ.get("CONSOLE_LIMIT") or 240)  # 秒 / seconds


def clean(text):
    return re.sub(r"\x1b\][^\x07]*\x07|\x1b\[[0-9;?]*[A-Za-z]", "", text)


def flat(text):
    return re.sub(r"\s", "", text)


def main():
    args = sys.argv[1:]
    cut = args.index("--")
    log, rules, command = args[0], [a.split("::", 1) for a in args[1:cut]], args[cut + 1 :]
    pty = PtyProcess.spawn(command, dimensions=(50, 220))
    raw = []

    def read():
        while True:
            try:
                raw.append(pty.read(4096))
            except EOFError:
                return

    reader = threading.Thread(target=read, daemon=True)
    reader.start()
    asked, seen_to = 0, 0
    end = time.time() + LIMIT
    killed = False
    while pty.isalive():
        if time.time() > end:
            pty.terminate(force=True)
            killed = True
            break
        if asked < len(rules):
            text = flat(clean("".join(raw)))
            at = text.find(flat(rules[asked][0]), seen_to)
            if at >= 0:
                time.sleep(0.3)
                pty.write(rules[asked][1] + "\r")
                seen_to = at + len(flat(rules[asked][0]))
                asked += 1
        time.sleep(0.05)
    reader.join(3)
    text = clean("".join(raw))
    if killed:
        text += f"\n(killed after {LIMIT} s)"
    with open(log, "w", encoding="utf-8") as f:
        f.write(text)
    print(f"exit={-999 if killed else pty.exitstatus} asked={asked}")


main()
