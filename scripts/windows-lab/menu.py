"""沒填通道時的選單（src/cli/src/pick.rs）在真的 Windows 主控台（ConPTY）裡：按鍵、篩選、取消、清單還沒到就按的 Enter。
用法：python menu.py <telepy.exe>（要 pywinpty、pyte）。Unix 的同一件事是 src/cli/tests/picker.rs。

The menu shown when the tunnel is left out (src/cli/src/pick.rs) in a real Windows console (ConPTY): keys, the filter,
cancelling, and an Enter pressed before the list is there. Usage: python menu.py <telepy.exe> (needs pywinpty and pyte).
src/cli/tests/picker.rs is the same on Unix."""

import http.server
import json
import os
import sys
import tempfile
import threading
import time

import pyte
from winpty import PtyProcess

TUNNELS = [
    {"id": i, "host_friendly_name": name, "health": health, "reverse_port": 7000 + i, "labels": [label], "last_seen_at": "2026-12-01T00:00:00Z"}
    for i, name, health, label in [(1, "box", "online", "home"), (2, "nas", "online", "office"), (3, "機房", "online", "東京"), (4, "old", "offline", "home")]
]
SLOW = {"seconds": 0.0}


class Server(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        status, body = 404, {"detail": "stop here"}
        if self.path.startswith("/api/reverse/server/dashboard"):
            time.sleep(SLOW["seconds"])
            status, body = 200, {"tunnels": TUNNELS, "latency": {"7001": 8.0}}
        elif self.path.endswith("/usernames"):
            status, body = 200, {"usernames": [{"id": 1, "username": "pi"}], "default_username_id": 1}
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class Console:
    def __init__(self, url, args):
        home = tempfile.mkdtemp()
        env = {k: v for k, v in os.environ.items() if k not in ("CI", "NO_COLOR", "TELEPY_PLAIN", "TERM")}
        env.update(TELEPY_CONFIG_DIR=home, TELEPY_SSH_DIR=home + "\\ssh", TELEPY_LANG="en", TELEPY_NO_KEYRING="1", TELEPY_NO_UPDATE_CHECK="1", TELEPY_URL=url, TELEPY_TOKEN="tpt_test")
        self.screen = pyte.Screen(90, 24)
        self.stream = pyte.Stream(self.screen)
        self.raw = ""
        self.pty = PtyProcess.spawn([sys.argv[1], *args], env=env, dimensions=(24, 90))
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        while True:
            try:
                data = self.pty.read(4096)
                self.raw += data
                self.stream.feed(data)
            except EOFError:
                return

    def text(self):
        return "\n".join(line.rstrip() for line in self.screen.display).strip()

    def wait(self, what):
        end = time.time() + 20
        while what not in self.text():
            if time.time() > end:
                raise AssertionError(f"never saw {what!r} in:\n{self.text()}")
            time.sleep(0.05)

    def end(self):
        end = time.time() + 20
        while self.pty.isalive():
            if time.time() > end:
                raise AssertionError(f"still running:\n{self.text()}")
            time.sleep(0.05)
        time.sleep(0.5)
        return self.pty.exitstatus, self.text()


def check(name, url, args, steps, code, want, never="Esc cancel"):
    console = Console(url, args)
    for what, keys in steps:
        if isinstance(what, str):
            console.wait(what)
        else:
            time.sleep(what)
        print(f"--- {name}\n{console.text()}\n")
        console.pty.write(keys)
    got, text = console.end()
    print(f"=== {name}: exit {got}\n{text}\n", flush=True)
    # 換到另一個畫面一次、回來一次。/ To the other screen once, and back once.
    opened, closed = console.raw.find("\x1b[?1049h"), console.raw.find("\x1b[?1049l")
    assert 0 <= opened < closed and console.raw.count("\x1b[?1049h") == console.raw.count("\x1b[?1049l") == 1, f"{name}: the other screen: {opened}, {closed}"
    assert got == code, f"{name}: exit {got}, not {code}"
    assert want in text and never not in text, f"{name}: {text!r}"


def main():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_port}"
    menu = "Esc cancel"
    check("Enter picks the first", url, ["ssh"], [(menu, "\r")], 1, "telepy ssh box@pi")
    check("the arrow keys", url, ["ssh"], [(menu, "\x1b[B"), ("> nas", "\r")], 1, "telepy ssh nas@pi")
    check("the filter, by label", url, ["sftp"], [(menu, "office"), ("1 of 4", "\r")], 1, "telepy sftp nas@pi")
    check("the filter, in Chinese", url, ["ssh"], [(menu, "東"), ("1 of 4", "\r")], 1, "telepy ssh 機房@pi")
    check("Tab completes, the arrows turn pages", url, ["ssh"], [(menu, "n"), ("Tab complete", "\t\x1b[C"), ("1 of 4", "\r")], 1, "telepy ssh nas@pi")
    check("Esc", url, ["ssh"], [(menu, "\x1b")], 130, "")
    check("Ctrl+C", url, ["ssh"], [(menu, "\x03")], 130, "")
    # 清單還沒到就按 Enter：選單出來時什麼都還沒選，Esc 才結束。/ Enter before the list is there: nothing is picked when the menu comes up; only Esc ends it.
    SLOW["seconds"] = 3.0
    check("Enter while it loads", url, ["ssh"], [(1.5, "\r\r"), (menu, ""), (1.0, "\x1b")], 130, "")
    print("the menu works in a Windows console")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
