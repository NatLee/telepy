"""選單（src/cli/src/pick.rs）在真的 Windows 主控台（ConPTY）裡：沒填通道時的裝置清單（按鍵、篩選、取消、清單還沒到就
按的鍵）、單獨打 `telepy` 的指令清單（選、再往下一層、Esc 回來）、可以勾好幾個的清單（空白鍵、Ctrl+A）、選完到開始之間的設定頁。
用法：python menu.py <telepy.exe>（要 pywinpty、pyte）。Unix 的同一件事是 src/cli/tests/picker.rs。

The menu (src/cli/src/pick.rs) in a real Windows console (ConPTY): the device list shown when the tunnel is left out
(keys, the filter, cancelling, keys pressed before the list is there), the command list of `telepy` alone (a pick, a
level further down, Esc back up), a list several are ticked in (Space, Ctrl+A), and the page of settings between a pick and
the start. Usage: python menu.py <telepy.exe>
(needs pywinpty and pyte). src/cli/tests/picker.rs is the same on Unix."""

import http.server
import json
import os
import pathlib
import shutil
import subprocess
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
        elif self.path == "/api/auth/user/profile":
            status, body = 200, {"id": 7, "username": "nat"}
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


def check(name, url, args, steps, code, want, never="Esc cancel", menus=1, without=None):
    """`without`：每一步按鍵之前畫面上都不能有的字。/ `without`: text the screen must not show before any step's keys."""
    console = Console(url, args)
    for what, keys in steps:
        if isinstance(what, str):
            console.wait(what)
        else:
            time.sleep(what)
        print(f"--- {name}\n{console.text()}\n")
        assert without is None or without not in console.text(), f"{name}: {without!r} in:\n{console.text()}"
        console.pty.write(keys)
    got, text = console.end()
    print(f"=== {name}: exit {got}\n{text}\n", flush=True)
    # 每張清單換到另一個畫面一次、回來一次。/ Each list goes to the other screen once, and comes back once.
    opened, closed = console.raw.find("\x1b[?1049h"), console.raw.find("\x1b[?1049l")
    assert 0 <= opened < closed and console.raw.count("\x1b[?1049h") == console.raw.count("\x1b[?1049l") == menus, f"{name}: the other screen: {opened}, {closed}, not {menus} time(s)"
    assert got == code, f"{name}: exit {got}, not {code}"
    assert want in text and never not in text, f"{name}: {text!r}"


def uninstall_keeps_what_a_tunnel_reads():
    """`telepy uninstall --purge` 在一台也是裝置的電腦上：通道的啟動腳本還要用的 telepy_known_hosts 留著，沒有通道時才刪。
    在暫時的家目錄裡、用 telepy.exe 的一份複本跑（它最後會刪掉自己）；真的 VPN 服務不碰。

    `telepy uninstall --purge` on a PC that is a device too: the telepy_known_hosts the tunnel's launcher reads stays, and
    goes only when no tunnel needs it. In a scratch home, with a copy of telepy.exe (it deletes itself at the end)."""
    for tunnel in (True, False):
        home = pathlib.Path(tempfile.mkdtemp())
        ssh = home / ".ssh"
        ssh.mkdir()
        exe = home / "bin" / "telepy.exe"
        exe.parent.mkdir()
        shutil.copy2(sys.argv[1], exe)
        (ssh / "telepy.conf").write_text("# >>> telepy srv >>>\nHost srv\n    HostName 127.0.0.1\n# <<< telepy srv <<<\n")
        (ssh / "telepy_known_hosts").write_text("srv ssh-ed25519 AAAA\n")
        launcher = ssh / "telepy-ab12cd34.ps1"
        if tunnel:
            launcher.write_text(f"$SshArgs = '-o StrictHostKeyChecking=yes -o UserKnownHostsFile={(ssh / 'telepy_known_hosts').as_posix()}'\n", encoding="ascii")
        env = {k: v for k, v in os.environ.items() if not k.startswith("TELEPY_")}
        env.update(USERPROFILE=str(home), HOME=str(home), APPDATA=str(home / "AppData"), TELEPY_LANG="en", TELEPY_NO_KEYRING="1", TELEPY_NO_UPDATE_CHECK="1", TELEPY_UNINSTALL_SKIP_SERVICE="1")
        done = subprocess.run([str(exe), "uninstall", "--yes", "--purge"], env=env, capture_output=True, text=True, encoding="utf-8", stdin=subprocess.DEVNULL, timeout=60)
        print(f"=== uninstall --purge, a tunnel on this PC: {tunnel}: exit {done.returncode}\n{done.stderr}{done.stdout}", flush=True)
        assert done.returncode == 0 and "Removed the telepy CLI" in done.stdout, "uninstall failed"
        assert (ssh / "telepy_known_hosts").exists() == tunnel, "telepy_known_hosts"
        assert launcher.exists() == tunnel and not (ssh / "telepy.conf").exists(), "the tunnel's launcher stays, Telepy's hosts go"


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
    # 清單還沒到就打的字：Windows 上一個都不留（`typed_before`），所以四台都還在，也沒有哪一台被選。
    # Characters typed before the list is there: Windows keeps none (`typed_before`), so all four are still listed and none is picked.
    # 「4 devices」也是「1 of 4 devices」的結尾，所以另外看沒有「 of 4」。/ "4 devices" also ends "1 of 4 devices", so " of 4" is looked for as well.
    check("a name while it loads", url, ["ssh"], [(1.5, "na"), (menu, ""), (1.0, ""), ("4 devices", "\x1b")], 130, "", without=" of 4")
    SLOW["seconds"] = 0.0
    # 單獨打 telepy：指令清單。選了不必再問的就照跑；還缺哪一台的接著問；有子指令的往下一層，Esc 回來；最上層的 Esc 是原本那段說明。
    # telepy alone: the list of commands. One that asks nothing more runs; one lacking the device asks next; one with
    # subcommands goes a level down and Esc comes back; Esc at the top is the text it always printed.
    top = "Esc help"
    check("telepy alone: a command", url, [], [(top, "ls"), ("List tunnels", "\r")], 0, "telepy ls", never=top)
    check("telepy alone: then the device", url, [], [(top, "ssh"), ("A shell or one command", "\r"), (menu, "\r")], 1, "telepy ssh box@pi", menus=2)
    check("telepy alone: a level down and back", url, [], [(top, "keys\r"), ("Esc back", "\x1b"), (top, "\x03")], 130, "", never=top, menus=3)
    check("telepy alone: Esc", url, [], [(top, "\x1b")], 2, "requires a subcommand", never=top)
    # 可以勾好幾個的清單：空白鍵勾一條，Ctrl+A 全部勾起來；Esc 什麼都不做。/ A list several are ticked in: Space ticks one, Ctrl+A all of them; Esc does nothing.
    check("Space and Ctrl+A tick", url, ["config", "install"], [("Choose tunnels for your ssh config", " "), ("1 selected", "\x01"), ("4 selected", "\x1b")], 130, "")
    # 選完、開始之前那一頁：設定與預設值，→ 換一個，Esc 回清單。/ The page between the pick and the start: settings and defaults, → changes one, Esc goes back to the list.
    page = "More options: telepy lan scan"
    check("the page before the start", url, ["lan", "scan"], [(menu, "\r"), (page, "\x1b[B\x1b[B"), ("> Read web pages found  < yes >", "\x1b[C"), ("Will run: telepy lan scan box --no-identify", "\r")], 1, "telepy lan scan box --no-identify", menus=2)
    check("the page before the start: Esc, another one", url, ["lan", "scan"], [(menu, "\r"), (page, "\x1b"), (menu, "nas\r"), ("telepy lan scan nas", "\x03")], 130, "", menus=4)
    # `telepy examples`：清單、翻開一頁、下一個、Esc 回清單、Esc 離開；從頭到尾只換到另一個畫面一次。
    # `telepy examples`: the list, a page, the next one, Esc back to the list, Esc to leave; the other screen is gone to once for all of it.
    check("examples: a page, the next one and back", url, ["examples"], [("Enter show it", "\r"), ("1 / 15", "\x1b[C"), ("2 / 15", "\x1b"), ("Enter show it", "\x1b")], 130, "", never="Enter print it")
    check("examples: Enter prints the one that is open", url, ["examples"], [("Enter show it", "\r"), ("Enter print it", "\r")], 0, "telepy ls", never="Enter print it")
    uninstall_keeps_what_a_tunnel_reads()
    print("the menus work in a Windows console")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
