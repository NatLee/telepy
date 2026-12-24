"""`telepy vpn` 還在設定網路時按 Ctrl+C（src/cli/src/vpn_engine/stop.rs），在真的 Windows 主控台（ConPTY）裡：每一輪晚一點按，
從程式剛開始到「VPN up」之後。按下去就是收工：結束碼 0、最後一行「VPN down.」、沒有錯誤，路由與名稱規則都沒留下。
用法：python vpnstop.py <telepy.exe>（系統管理員；要 pywinpty、pyte）。伺服器是假的、VPN 走裝置代理那條路（不必有裝置）。
只導 198.51.100.0/24（文件用的網段），不用 --all：跑這個測試的電腦自己還要連網。

Ctrl+C while `telepy vpn` is still setting the network up (src/cli/src/vpn_engine/stop.rs), in a real Windows console
(ConPTY): each round presses a little later, from the program's start to after "VPN up". A press is a stop: exit code 0,
"VPN down." as the last line, no error, and neither the route nor the name rule left. Usage: python vpnstop.py <telepy.exe>
(as administrator; needs pywinpty and pyte). The server is a stand-in and the VPN goes the device proxy's way (no device
needed). Only 198.51.100.0/24 (a network for documentation) is routed, never --all: the machine running this needs its own."""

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

if sys.argv[1] == "--inside":
    # 主控台裡的那一層：它不理 Ctrl+C，telepy 結束後才印結束碼；印完先不走，理由同 scp.py。
    # The layer inside the console: Ctrl+C is not for it, and it prints the exit code once telepy has ended. Why it stays
    # a while after that: scp.py.
    signal.signal(signal.SIGINT, lambda *_: None)
    print("go", flush=True)
    print(f"\n{subprocess.call(sys.argv[2:])} was the exit code", flush=True)
    time.sleep(5)
    sys.exit(0)

import pyte
from winpty import PtyProcess

TELEPY = str(pathlib.Path(sys.argv[1]).resolve())
HOME = tempfile.mkdtemp()
NET, DOMAIN = "198.51.100.0/24", "lab.telepy.test"
KILLED = 0xC000013A  # STATUS_CONTROL_C_EXIT：沒有人在聽 Ctrl+C 時 Windows 自己結束程式。/ What Windows ends a program with when nobody listens for Ctrl+C.
STEP = 0.12
ENDED = " was the exit code"
LEFT = f"@(Get-NetRoute -DestinationPrefix {NET} -ErrorAction SilentlyContinue).ForEach({{ 'route ' + $_.DestinationPrefix }}); @(Get-DnsClientNrptRule | Where-Object Comment -eq 'telepy vpn').ForEach({{ 'name rule ' + $_.Namespace }})"


class Server(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        status, body = 404, {"detail": "not here"}
        if self.path.startswith("/api/reverse/server/dashboard"):
            status, body = 200, {"tunnels": [{"id": 1, "host_friendly_name": "box", "health": "online", "reverse_port": 7001, "is_owner": True, "labels": []}], "latency": {}}
        elif self.path == "/api/auth/user/profile":
            status, body = 200, {"id": 7, "username": "nat"}
        elif self.path.endswith("/usernames"):
            status, body = 200, {"usernames": [{"id": 1, "username": "pi"}], "default_username_id": 1}
        elif self.path == "/api/proxy/tunnels":
            status, body = 200, {"enabled": True, "tunnels": [{"id": 1, "name": "box", "accounts": ["pi"], "default_account": "pi"}], "endpoints": {"websocket": "ws://127.0.0.1:9/ws/proxy/"}}
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class Console:
    def __init__(self, url):
        env = {k: v for k, v in os.environ.items() if k not in ("CI", "NO_COLOR", "TELEPY_PLAIN", "TERM")}
        env.update(TELEPY_CONFIG_DIR=HOME, TELEPY_SSH_DIR=HOME + "\\ssh", TELEPY_LANG="en", TELEPY_NO_KEYRING="1", TELEPY_NO_UPDATE_CHECK="1", TELEPY_URL=url, TELEPY_TOKEN="tpt_test", PYTHONIOENCODING="utf-8")
        self.screen = pyte.Screen(110, 40)
        self.stream = pyte.Stream(self.screen)
        self.raw = ""
        self.pty = PtyProcess.spawn([sys.executable, __file__, "--inside", TELEPY, "vpn", "box", NET, "--over", "proxy", "--dns-domain", DOMAIN], env=env, dimensions=(40, 110))
        threading.Thread(target=self.read, daemon=True).start()
        self.wait("go")
        self.began = time.time()

    def read(self):
        while True:
            try:
                data = self.pty.read(4096)
            except EOFError:
                return
            self.raw += data
            self.stream.feed(data)

    def text(self):
        return "\n".join(line.rstrip() for line in self.screen.display).strip()

    def wait(self, what, seconds=60):
        end = time.time() + seconds
        while what not in self.text():
            if time.time() > end:
                raise AssertionError(f"never saw {what!r} in:\n{self.text()}")
            time.sleep(0.01)


def left():
    done = subprocess.run(["powershell", "-NoProfile", "-Command", LEFT], capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=60)
    assert done.returncode == 0, done.stderr
    return done.stdout.split("\n")[:-1]


def press(url, after):
    """一輪：`after` 秒後按一次；`None` = 等到「VPN up」再按。/ One round: a press after that many seconds; `None` = once "VPN up" is there."""
    console = Console(url)
    if after is None:
        console.wait("VPN up")
    else:
        time.sleep(after)
    seen = console.text()
    pressed = time.time()
    came_up = pressed - console.began
    console.pty.write("\x03")
    answered = None
    while ENDED not in console.text() and time.time() < pressed + 60:
        if answered is None and ("Stopping" in console.text() or "VPN down." in console.text()):
            answered = time.time() - pressed
        time.sleep(0.01)
    console.wait(ENDED, 0)
    took, text, still = time.time() - pressed, console.text(), left()
    *lines, code = [line.strip() for line in text.split(ENDED)[0].splitlines() if line.strip()]
    code = int(code) & 0xFFFFFFFF
    # 沒有人在聽之前按的：Windows 直接結束它，什麼都還沒動。/ Pressed before anybody listened: Windows ends it, and nothing had been touched.
    kind = "up" if "VPN up" in seen else "early" if code in (KILLED, 130) else "setting up"
    wrong = [f"left behind: {still}"] if still else []
    if kind != "early":
        wrong += [f"exit {code}"] if code else []
        wrong += [] if lines[-1].endswith(" VPN down.") else ["the last line is not VPN down."]
        wrong += [f"says {bad!r}" for bad in ("✗", "adding the route", "did not take", "no default route", "could not") if bad in text]
    went_on = kind == "setting up" and "VPN up" in text
    print(f"{'once up' if after is None else f'{after * 1000:4.0f} ms'}  {kind:10}  exit {code}  answered {'-' if answered is None else f'{answered * 1000:.0f} ms'}  ended {took * 1000:.0f} ms  {'came up all the same  ' if went_on else ''}{'; '.join(wrong) or 'ok'}", flush=True)
    if wrong:
        print(f"--- the screen at the press\n{seen}\n--- at the end\n{text}\n---", flush=True)
    return kind, not wrong, came_up, went_on


def main():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_port}"
    assert not left(), "this computer already has the route or the rule"
    # 先完整起來一次：知道要多久，也先付掉第一次裝網卡驅動的時間。/ Up once in full first: how long it takes, with the adapter's driver installed by it.
    results = [press(url, None), press(url, None)]
    last = results[-1][2]
    print(f"up after {last * 1000:.0f} ms", flush=True)
    results += [press(url, i * STEP) for i in range(int((last + 0.6) / STEP) + 1)]
    kinds, wrong, went_on = [r[0] for r in results], sum(not r[1] for r in results), sum(r[3] for r in results)
    print(f"{len(results)} rounds: {', '.join(f'{kinds.count(k)} {k}' for k in ('early', 'setting up', 'up'))}; {wrong} wrong, {went_on} came up all the same", flush=True)
    assert not wrong, "see the lines above"
    # 按下去那一刻剛好設定完、畫面還沒畫出來的，照樣會有「VPN up」：每輪差 120 毫秒，最多一兩輪。以前是全部。
    # A press at the very moment the set-up ends, before the screen shows it, still gets its "VPN up": with 120 ms between
    # the rounds that is one or two of them. It used to be all.
    assert went_on <= 2, f"{went_on} presses during the set-up did not stop it"
    # 沒有幾輪真的按在設定途中，就什麼也沒證明。/ Without a few rounds pressed during the set-up, nothing is proved.
    assert kinds.count("setting up") >= 5, f"only {kinds.count('setting up')} presses met the set-up"


main()
