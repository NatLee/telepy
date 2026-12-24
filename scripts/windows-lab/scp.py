"""`telepy scp` 自己傳檔（src/cli/src/xfer/）在真的 Windows 主控台（ConPTY）裡：Windows 的 ssh.exe 登入這台電腦自己的
OpenSSH Server（密碼在主控台打），上傳與下載一個資料夾、傳到一半按 Ctrl+C、在密碼提示按 Ctrl+C。
還有 `telepy ssh` 開 shell（src/cli/src/cmd/ssh.rs）：那一行「正在連到…」與第二次起一起問的事。
用法：python scp.py <telepy.exe> <帳號> <密碼>（要 pywinpty、pyte）。Unix 的同一件事是 src/cli/tests/scp.rs、ssh.rs。

`telepy scp` copying by itself (src/cli/src/xfer/) in a real Windows console (ConPTY): Windows' ssh.exe signs in to this
computer's own OpenSSH Server (the password is typed at the console), a folder goes up and comes back, Ctrl+C halfway,
Ctrl+C at the password prompt. Also a shell with `telepy ssh` (src/cli/src/cmd/ssh.rs): the line "Connecting to …" and
the questions asked at once from the second time on. Usage: python scp.py <telepy.exe> <account> <password> (needs
pywinpty and pyte). src/cli/tests/scp.rs and ssh.rs are the same on Unix. sftp.py uses the console and the server from
here."""

import ctypes
import hashlib
import http.server
import json
import os
import pathlib
import signal
import subprocess
import sys
import tempfile
import threading
import time


def console_mode():
    kernel = ctypes.windll.kernel32
    kernel.GetStdHandle.restype = ctypes.c_void_p
    mode = ctypes.c_uint32()
    return mode.value if kernel.GetConsoleMode(ctypes.c_void_p(kernel.GetStdHandle(-10)), ctypes.byref(mode)) else None


if sys.argv[1:2] == ["--inside"]:
    # 主控台裡的那一層：telepy 結束後主控台還在，看得到它留下的模式。/ The layer inside the console: it outlives telepy, so the mode it leaves can be seen.
    signal.signal(signal.SIGINT, lambda *_: None)
    before = console_mode()
    code = subprocess.call(sys.argv[2:])
    print(f"\nexit={code} mode={'kept' if console_mode() == before else f'{before} became {console_mode()}'}", flush=True)
    # 印完先不走：pywinpty 一看到程式結束、管子剛好是空的就不再讀，ConPTY 還沒畫出來的最後一行就不見了（130 次裡 2 次）。
    # Not gone at once: pywinpty stops reading when the program has ended and the pipe is empty at that moment, and the
    # last line, not yet drawn by ConPTY, is lost (2 times in 130).
    time.sleep(5)
    sys.exit(0)

import pyte
from winpty import PtyProcess

TELEPY, ACCOUNT, PASSWORD = sys.argv[1:]
TELEPY = str(pathlib.Path(TELEPY).resolve())
HERE, HOME = pathlib.Path(tempfile.mkdtemp()), pathlib.Path(tempfile.mkdtemp())
THERE = pathlib.Path(os.environ["SystemDrive"] + "\\Users") / ACCOUNT


class Server(http.server.BaseHTTPRequestHandler):
    # 到齊 `want` 個問題才回答；等不到就記下來。/ It answers once `want` questions are there; when they never are, that is noted.
    asked, want, late, came = [], 0, False, threading.Condition()

    def log_message(self, *_):
        pass

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        self.do_GET()

    def do_GET(self):
        with Server.came:
            Server.asked.append(self.path)
            Server.came.notify_all()
            if not Server.came.wait_for(lambda: len(Server.asked) >= Server.want, 10):
                Server.late = True
        if self.path == "/api/auth/user/profile":
            body = {"id": 7, "username": "nat"}
        elif self.path.endswith("/ssh-check"):
            body = {"ready": True, "problems": []}
        elif self.path.startswith("/api/reverse/server/dashboard"):
            body = {"tunnels": [{"id": 1, "host_friendly_name": "box", "health": "online", "reverse_port": 7001, "is_owner": True, "labels": []}], "latency": {}}
        elif self.path.endswith("/usernames"):
            body = {"usernames": [{"id": 3, "username": ACCOUNT}], "default_username_id": 3}
        else:
            body = {"known_hosts": "", "server": {"alias": "telepy-ssh"}, "hosts": [{"alias": "box-pi"}], "config": f"Host telepy-ssh\n    HostName 127.0.0.1\nHost box-pi\n    HostName 127.0.0.1\n    User {ACCOUNT}\n    StrictHostKeyChecking no\n"}
        data = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def around(more):
    env = {k: v for k, v in os.environ.items() if k not in ("CI", "NO_COLOR", "TELEPY_PLAIN", "TERM")}
    return env | {"TELEPY_CONFIG_DIR": str(HOME), "TELEPY_SSH_DIR": str(HOME / "ssh"), "TELEPY_LANG": "en", "TELEPY_NO_KEYRING": "1", "TELEPY_NO_UPDATE_CHECK": "1", "PYTHONIOENCODING": "utf-8"} | more


class Console:
    def __init__(self, url, args, first="", command=("scp", "--no-check"), rows=30):
        """`url` = None：用存好的登入。/ `url` = None: with the stored sign-in."""
        env = around({"PATH": ";".join(filter(None, [first, os.environ["PATH"]]))} | ({"TELEPY_URL": url, "TELEPY_TOKEN": "tpt_test"} if url else {}))
        self.screen = pyte.Screen(100, rows)
        self.stream = pyte.Stream(self.screen)
        self.raw = ""
        self.most = 0
        self.pty = PtyProcess.spawn([sys.executable, __file__, "--inside", TELEPY, *command, *args], env=env, cwd=str(HERE), dimensions=(rows, 100))
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        while True:
            try:
                data = self.pty.read(4096)
            except EOFError:
                return
            self.raw += data
            self.stream.feed(data)
            self.most = max(self.most, sum("%" in line for line in self.screen.display))

    def text(self):
        return "\n".join(line.rstrip() for line in self.screen.display).strip()

    def wait(self, what, seconds=60):
        end = time.time() + seconds
        while what not in self.text():
            if time.time() > end:
                raise AssertionError(f"never saw {what!r} in:\n{self.text()}")
            time.sleep(0.02)

    def sign_in(self):
        self.wait("password:")
        time.sleep(0.3)
        self.pty.write(PASSWORD + "\r")

    def end(self, name, seconds=240):
        self.wait("mode=", seconds)
        text = self.text()
        print(f"=== {name}\n{text}\n", flush=True)
        assert "mode=kept" in text, f"{name}: the console was left in another mode"
        assert PASSWORD not in text, f"{name}: the password was shown"
        assert "%" not in text and self.most <= 1, f"{name}: {self.most} lines of progress at once"
        return text


def tree(top):
    return {str(p.relative_to(top)): hashlib.sha256(p.read_bytes()).hexdigest() for p in top.rglob("*") if p.is_file()}


def huge(path):
    """6 GB 的稀疏檔。真的寫滿要半分鐘，之後磁碟還會忙很久，裝置跟著卡住。
    A sparse file of 6 GB. Really written it takes half a minute, and the disk stays busy long after, with the device stuck behind it."""
    path.write_bytes(b"")
    subprocess.run(["fsutil", "sparse", "setflag", str(path)], check=True)
    with open(path, "r+b") as f:
        f.seek((6 << 30) - 1)
        f.write(b"\0")


def nothing_left():
    end = time.time() + 15
    while True:
        parts = [str(p) for side in (HERE, THERE) for p in side.glob("**/.telepy-*.part")]
        ssh = subprocess.run(["powershell", "-NoProfile", "-Command", "(Get-CimInstance Win32_Process -Filter \"Name='ssh.exe'\").CommandLine"], capture_output=True, text=True).stdout
        if not parts and "box-pi" not in ssh:
            return
        assert time.time() < end, f"left: {parts} {ssh}"
        time.sleep(0.3)


def shells(url):
    """登入一次，開兩次 shell：密碼提示上面只有一行「正在連到…」，不會動；第二次五件事一起到。
    One sign-in, two shells: above the password prompt there is one line "Connecting to …", standing still; the second time all five questions come together."""
    subprocess.run([TELEPY, "login", url, "--with-token", "tpt_test"], env=around({}), check=True)
    for name, want in [("ssh, the first time", 0), ("ssh, the second time", 5)]:
        with Server.came:
            Server.asked, Server.want = [], want
        shell = Console(None, ["box"], command=("ssh",))
        shell.wait("password:")
        time.sleep(0.5)
        print(f"--- {name}, at the prompt\n{shell.text()}\n", flush=True)
        # 主機金鑰每次都是新的（假的 Telepy 不給），所以 ssh 會多說一句。/ The host key is new every time (the fake Telepy gives none), so ssh says a sentence of its own.
        above = [line for line in shell.text().split("password:")[0].splitlines()[:-1] if line and not line.startswith("Warning: Permanently added")]
        assert above == [f"… Connecting to box as {ACCOUNT}"], above
        assert len(Server.asked) == 5 and not Server.late, (Server.asked, Server.late)
        shell.pty.write(PASSWORD + "\r")
        shell.wait(f"\\{ACCOUNT}>")
        shell.pty.write("exit\r")
        shell.wait("mode=")
        assert "exit=0" in shell.text(), shell.text()
    Server.want = 0


def serve():
    sys.stdout.reconfigure(encoding="utf-8")
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}"


def main():
    url = serve()
    shells(url)
    photos = HERE / "照片"
    (photos / "深").mkdir(parents=True)
    (photos / "big.bin").write_bytes(os.urandom(1 << 20) * 300)
    for i in range(60):
        (photos / "深" / f"小 檔 {i}.txt").write_text(f"{i}\n" * i, encoding="utf-8")

    up = Console(url, ["-r", "照片", "box:"])
    up.sign_in()
    up.wait("%")
    print(f"--- on the way up\n{up.text()}\n", flush=True)
    text = up.end("up")
    assert "exit=0" in text and "✓ scp  照片 → box:~/照片 (61 files, 300.0 MB" in text, text
    assert tree(THERE / "照片") == tree(photos)

    down = Console(url, ["-r", "box:照片", "back"])
    down.sign_in()
    text = down.end("down")
    assert "exit=0" in text and "✓ scp  " in text and "(61 files, 300.0 MB" in text, text
    assert tree(HERE / "back") == tree(photos)
    nothing_left()

    # 多快，跟系統的 scp（--plain）輪流：不能慢過它的一倍半（管子沒接好的話是十倍，見 xfer/pipes.rs）。
    # How fast, in turn with the system's scp (--plain): never half as slow again (with the wrong pipes it is ten times, see xfer/pipes.rs).
    (HERE / "speed.bin").write_bytes(os.urandom(1 << 20) * 200)
    best = {}
    for _ in range(3):
        for way, args in [("up", ["speed.bin", "box:speed.bin"]), ("down", ["box:speed.bin", "speed2.bin"])]:
            for who, more in [("telepy", []), ("scp", ["--plain"])]:
                timed = Console(url, [*more, *args])
                timed.sign_in()
                began = time.time()
                timed.wait("mode=", 240)
                took = time.time() - began
                assert "exit=0" in timed.text(), timed.text()
                best[way, who] = min(took, best.get((way, who), took))
                print(f"200 MB {way}, {who}: {took:.1f} s", flush=True)
    for way in ("up", "down"):
        assert best[way, "telepy"] < best[way, "scp"] * 1.5 + 0.5, f"{way}: {best}"

    (HERE / "a").write_text("a")
    # PATH 上先找到 Git 附的 ssh：它沒有主控台可以問密碼，所以整件事照舊是系統的 scp。/ Git's ssh first on PATH: it would have no console to ask on, so the whole copy is the system's scp as before.
    git = Console(url, ["a", "box:git.txt"], first="C:\\Program Files\\Git\\usr\\bin")
    git.sign_in()
    git.wait("mode=")
    print(f"=== Git's ssh\n{git.text()}\n", flush=True)
    assert "exit=0 mode=kept" in git.text() and "✓" not in git.text() and (THERE / "git.txt").read_text() == "a", git.text()
    nothing_left()

    # 傳到一半按 Ctrl+C：舊檔一字不差、沒有暫存檔、沒有留下 ssh。/ Ctrl+C halfway: the old file is as it was, no temporary file, no ssh.
    for name, source, target, args in [("stop up", HERE / "huge", THERE / "huge", ["huge", "box:"]), ("stop down", THERE / "huge2", HERE / "huge2", ["box:huge2", "."])]:
        huge(source)
        target.write_text("the old one")
        stop = Console(url, args)
        stop.sign_in()
        stop.wait("%")
        time.sleep(0.5)
        stop.pty.write("\x03")
        text = stop.end(name)
        assert "Stopped. The file was not copied." in text and "exit=0" not in text, text
        assert target.read_text() == "the old one"
        nothing_left()
        source.unlink()

    # 在密碼提示按 Ctrl+C；打錯一次再打對。/ Ctrl+C at the password prompt; a wrong password, then the right one.
    asked = Console(url, ["a", "box:asked"])
    asked.wait("password:")
    time.sleep(0.3)
    asked.pty.write("\x03")
    text = asked.end("Ctrl+C at the prompt")
    assert "exit=0" not in text and not (THERE / "asked").exists(), text
    nothing_left()
    wrong = Console(url, ["a", "box:asked"])
    wrong.wait("password:")
    time.sleep(0.3)
    wrong.pty.write("wrong\r")
    wrong.wait("try again")
    time.sleep(0.5)
    wrong.pty.write(PASSWORD + "\r")
    text = wrong.end("a wrong password first")
    assert "exit=0" in text and (THERE / "asked").read_text() == "a", text
    nothing_left()
    print("telepy ssh and scp in a Windows console: all as expected")


if __name__ == "__main__":
    main()
