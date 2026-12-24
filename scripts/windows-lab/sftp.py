"""`telepy sftp` 自己的提示（src/cli/src/sftp/）在真的 Windows 主控台（ConPTY）裡，對這台電腦自己的 OpenSSH Server：密碼在主控台打，
接著打指令、按 Tab 與方向鍵、傳中文名稱的資料夾、傳到一半按 Ctrl+C、`!` 指令、連線被切斷。不對的先記下來接著做，最後一起說。
用法：python sftp.py <telepy.exe> <帳號> <密碼>。Unix 的同一件事是 src/cli/tests/sftp.rs。

`telepy sftp`'s own prompt (src/cli/src/sftp/) in a real Windows console (ConPTY), against this computer's own OpenSSH
Server: the password is typed at the console, then commands, Tab and the arrows, a folder with Chinese names, Ctrl+C
halfway through a copy, a `!` command, a connection cut off. What is wrong is noted, the rest goes on, and all of it is
said at the end. Usage: python sftp.py <telepy.exe> <account> <password>. src/cli/tests/sftp.rs is the same on Unix."""

import os
import re
import subprocess
import time

from scp import ACCOUNT, HERE, THERE, Console, huge, nothing_left, serve, tree

WRONG = []


def step(name, do):
    try:
        do()
        print(f"ok   {name}", flush=True)
    except (AssertionError, OSError) as e:
        WRONG.append(name)
        print(f"BAD  {name}: {e}\n", flush=True)
        return False
    return True


def same(got, want):
    assert got == want, f"\n  got  {got!r}\n  want {want!r}"


class Prompt(Console):
    def __init__(self, url):
        super().__init__(url, ["box"], command=("sftp", "--no-check"), rows=60)
        self.sign_in()
        self.prompt("~")
        assert f"Connected to box as {ACCOUNT}." in self.text(), self.text()

    def last(self):
        return self.text().rsplit("\n", 1)[-1]

    def wait_until(self, true, what, seconds=30):
        end = time.time() + seconds
        while not true():
            assert time.time() < end, f"never saw {what} in:\n{self.text()}"
            time.sleep(0.02)

    def prompt(self, folder, seconds=120):
        """等空的提示回來，要在 `folder`。/ Wait for the empty prompt to come back, in `folder`."""
        self.wait_until(lambda: re.fullmatch(r"box:[^>]*>", self.last()), "an empty prompt", seconds)
        same(self.last(), f"box:{folder}>")

    def types(self, keys, line):
        """打字，等那一行變成 `line`。/ Type, and wait for the line to become `line`."""
        self.pty.write(keys)
        self.wait_until(lambda: self.last().endswith(f"> {line}".rstrip()), f"the line {line!r}")

    def run(self, line, folder, keys=None):
        """打一行，等提示在 `folder` 回來；回中間印的。/ Type a line and wait for the prompt in `folder`; returns what is printed in between."""
        self.types(keys or line, line)
        asked = self.last()
        self.pty.write("\r")
        self.wait_until(lambda: self.last() != asked, f"an answer to {line!r}")
        self.prompt(folder)
        return "\n".join(self.text().rsplit(f"{asked}\n", 1)[-1].split("\n")[:-1]).strip()

    def stops(self, line, folder, source, target):
        """傳到一半按 Ctrl+C。/ Ctrl+C halfway through a copy."""
        huge(source)
        target.write_text("the old one")
        self.types(line, line)
        self.pty.write("\r")
        self.wait("%")
        time.sleep(0.5)
        pressed = time.time()
        self.pty.write("\x03")
        self.prompt(folder)
        said = self.text().rsplit(f"> {line}\n", 1)[-1]
        print(f"     after {time.time() - pressed:.1f} s: {said}", flush=True)
        assert "Stopped. The file was not copied." in said, self.text()
        same(target.read_text(), "the old one")
        source.unlink()


def main():
    url = serve()
    photos = HERE / "照片"
    (photos / "深").mkdir(parents=True)
    (photos / "big.bin").write_bytes(os.urandom(1 << 20) * 100)
    for i in range(40):
        (photos / "深" / f"小 檔 {i}.txt").write_text(f"{i}\n" * i, encoding="utf-8")
    work = THERE / "工作"

    t = Prompt(url)
    at = "~/工作"

    def copied(line, keys, want, got):
        said = t.run(line, at, keys)
        assert said.startswith(want), said
        same(tree(got), tree(photos))

    def twice():
        # ↑ 叫回上一行，Ctrl+C 清掉它，提示還在。/ ↑ brings the last line back, Ctrl+C clears it, and the prompt is still there.
        line = "!echo hello from cmd"
        t.types("\x1b[A", line)
        t.pty.write("\x03")
        t.prompt(at)
        assert f"> {line}^C" in t.text(), t.text()

    def clears():
        t.pty.write("\x0c")
        t.wait_until(lambda: t.text() == "box:~>", "a screen with the prompt alone")
        t.most = 0

    for name, do in [
        ("mkdir", lambda: same((t.run("mkdir 工作", "~"), work.is_dir()), ("", True))),
        ("cd, a name on the device completed with Tab", lambda: same(t.run("cd 工作/", at, "cd 工\t"), "")),
        ("put, a name on this computer completed with Tab", lambda: copied("put -r 照片\\", "put -r 照\t", "✓ sftp  照片\\ → box:~/工作/照片 (41 files, 100.0 MB", work / "照片")),
        ("get", lambda: copied("get -r 照片 back", None, "✓ sftp  照片 → back (41 files, 100.0 MB", HERE / "back")),
        ("ls", lambda: same(t.run("ls -1 照片", at), "深/\nbig.bin")),
        ("ls -l", lambda: same([line.split()[-1] for line in t.run("ls -l 照片", at).splitlines()], ["深/", "big.bin"])),
        ("rm *", lambda: same(t.run("rm 照片/深/*.txt", at), "✓ 40 files removed.")),
        ("rmdir", lambda: same(t.run("rmdir 照片/深", at), "")),
        ("rmdir, not empty", lambda: same(t.run("rmdir 照片", at), "✗ 照片: it is not empty")),
        ("rename", lambda: same((t.run("rename 照片/big.bin 大.bin", at), (work / "大.bin").exists()), ("", True))),
        ("no such file", lambda: same(t.run("get nothing", at), "✗ nothing: it is not there")),
        ("no such command", lambda: same(t.run("mv a b", at), "✗ There is no command `mv` here. Did you mean `rename`?")),
        ("lls", lambda: same(sorted(t.run("lls /b 照片", at).split()), ["big.bin", "深"])),
        ("!", lambda: same(t.run("!echo hello from cmd", at), "hello from cmd")),
        ("up arrow, Ctrl+C", twice),
        ("Ctrl+C on the way up", lambda: t.stops("put huge", at, HERE / "huge", work / "huge")),
        ("Ctrl+C on the way down", lambda: t.stops("get huge2", at, work / "huge2", HERE / "huge2")),
        ("one line of progress", lambda: same(t.most, 1)),
        ("pwd", lambda: same(t.run("pwd", at).replace("\\", "/")[-3:], "/工作")),
        ("df", lambda: print(t.run("df -h", at))),
        ("cd up", lambda: same(t.run("cd ..", "~"), "")),
        ("cd to a drive", lambda: same(t.run("cd /C:/", "/C:/"), "")),
        ("cd home", lambda: same(t.run("cd", "~"), "")),
        ("Ctrl+L", clears),
    ]:
        if not step(name, do):
            # 清掉打到一半的，回到提示再做下一個。/ Clear what is half typed, and do the next one from a prompt.
            t.pty.write("\x03")
            time.sleep(2)

    def leaves():
        t.pty.write("exit\r")
        text = t.end("a session")
        assert "exit=0" in text, text
        nothing_left()

    def cut_off():
        cut = Prompt(url)
        subprocess.run(["powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='ssh.exe'\" | Where-Object CommandLine -like '*box-pi*' | ForEach-Object { Stop-Process -Force -Id $_.ProcessId }"], check=True)
        text = cut.end("cut off")
        assert "✗ The connection to the device was lost." in text and "exit=255" in text, text
        nothing_left()

    def stopped_at_the_password():
        asked = Console(url, ["box"], command=("sftp", "--no-check"))
        asked.wait("password:")
        time.sleep(0.3)
        asked.pty.write("\x03")
        text = asked.end("Ctrl+C at the password prompt")
        assert "exit=0" not in text and "Connected" not in text, text
        nothing_left()

    step("exit", leaves)
    step("the connection cut off", cut_off)
    step("Ctrl+C at the password prompt", stopped_at_the_password)
    assert not WRONG, f"{len(WRONG)} wrong: {WRONG}"
    print("telepy sftp in a Windows console: all as expected")


main()
