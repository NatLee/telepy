"""選單（src/cli/src/pick.rs）在真的 Windows 主控台（ConPTY）裡：沒填通道時的裝置清單（按鍵、篩選、取消、清單還沒到就
按的鍵）、單獨打 `telepy` 的指令清單（選、再往下一層、Esc 回來）、可以勾好幾個的清單（空白鍵、Ctrl+A）、選完到開始之間的設定頁，
`telepy ssh <通道>/` 選裝置後面的主機，以及指令缺了什麼就問的那幾種：`telepy login` 沒寫網址、還沒登入的指令先問要不要登入、
`telepy rm` / `rejoin` 沒寫通道或做法。
用法：python menu.py <telepy.exe>（要 pywinpty、pyte）。Unix 的同一件事是 src/cli/tests/picker.rs。

The menu (src/cli/src/pick.rs) in a real Windows console (ConPTY): the device list shown when the tunnel is left out
(keys, the filter, cancelling, keys pressed before the list is there), the command list of `telepy` alone (a pick, a
level further down, Esc back up), a list several are ticked in (Space, Ctrl+A), the page of settings between a pick and
the start, the machines behind a device (`telepy ssh <tunnel>/`), and what a command asks for when it was left out: the
address of `telepy login`, a sign-in before a command that has none, the tunnel and the way of `telepy rm` / `rejoin`.
Usage: python menu.py <telepy.exe> (needs pywinpty and pyte). src/cli/tests/picker.rs is the same on Unix."""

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
# `telepy rm` / `rejoin` 的清單：自己的兩條（其中一條叫 `1`，是另一條的 id）與別人分享的一條。/ The list for `telepy rm` /
# `rejoin`: two of one's own (one of them called `1`, which is the other's id) and one shared by somebody else.
OWN = [
    {"id": i, "host_friendly_name": name, "health": "online", "reverse_port": 7000 + i, "labels": [], "last_seen_at": "2026-12-01T00:00:00Z", "is_owner": owner, "user_permission": "admin" if owner else "view"}
    for i, name, owner in [(1, "box", True), (5, "1", True), (4, "theirs", False)]
]
LIST = {"tunnels": TUNNELS}
# 裝置後面的主機：沒有 SSH 的、SSH 不在 22 的、手動加而沒掃過的。/ The machines behind a device: one without SSH, one whose SSH is
# not on 22, one added by hand that no scan has seen.
HOSTS = [
    {"id": 3, "address": "192.168.1.20", "label": "printer", "hostname": "", "open_ports": [631], "last_seen": "2026-12-01T00:00:00Z"},
    {"id": 5, "address": "192.168.1.30", "label": "nas", "hostname": "", "ssh_port": 22, "open_ports": [22, 2222], "services": [{"port": 2222, "proto": "ssh"}], "last_seen": "2026-12-01T00:00:00Z"},
    {"id": 6, "address": "192.168.1.40", "label": "camera", "hostname": "", "ssh_port": 22, "open_ports": []},
]
# 問過伺服器的路徑（每個案例開始時清掉）。/ The paths the server was asked for (emptied when a case starts).
PATHS = []


class Server(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        PATHS.append(self.path)
        status, body = 404, {"detail": "stop here"}
        if self.path.startswith("/api/reverse/server/dashboard"):
            time.sleep(SLOW["seconds"])
            status, body = 200, {"tunnels": LIST["tunnels"], "latency": {"7001": 8.0}}
        elif self.path == "/api/auth/user/profile":
            status, body = 200, {"id": 7, "username": "nat"}
        elif self.path.endswith("/lan/hosts"):
            status, body = 200, {"hosts": HOSTS, "lan": {}}
        elif self.path.endswith("/usernames"):
            status, body = 200, {"usernames": [{"id": 1, "username": "pi"}], "default_username_id": 1}
        elif self.path == "/.well-known/oauth-authorization-server":
            # 有這一份的就是一台 Telepy：`telepy login` 問來的網址先看它。/ A server that has this is a Telepy: `telepy login` looks at it before it takes an address it asked for.
            status, body = 200, {"authorization_endpoint": "http://127.0.0.1:9/authorize", "token_endpoint": "http://127.0.0.1:9/token", "registration_endpoint": "http://127.0.0.1:9/register"}
        elif self.path.endswith("/delete-check"):
            tunnel = int(self.path.split("/")[-2])
            status, body = 200, {"tunnel": {"id": tunnel, "reverse_port": 7000 + tunnel}, "online": True, "accounts": ["pi"]}
        self.answer(status, body)

    # 會改東西的請求一律到此為止（404）：選了哪一條、哪種做法，看路徑就知道。/ A request that would change something stops
    # here (404): its path says which tunnel and which way were picked.
    def do_POST(self):
        PATHS.append(self.path)
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        self.answer(404, {"detail": "stop here"})

    do_DELETE = do_POST

    def answer(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class Console:
    def __init__(self, url, args, without=(), home=None):
        """`without`：不給的環境變數（`TELEPY_TOKEN` = 沒登入，再加 `TELEPY_URL` = 連伺服器都沒說）；`home`：沿用的設定資料夾。
        `without`: environment variables left out (`TELEPY_TOKEN` = not signed in, `TELEPY_URL` as well = no server named
        either); `home`: a settings folder to go on with."""
        self.home = home = home or tempfile.mkdtemp()
        env = {k: v for k, v in os.environ.items() if k not in ("CI", "NO_COLOR", "TELEPY_PLAIN", "TERM")}
        env.update(TELEPY_CONFIG_DIR=home, TELEPY_SSH_DIR=home + "\\ssh", TELEPY_LANG="en", TELEPY_NO_KEYRING="1", TELEPY_NO_UPDATE_CHECK="1", TELEPY_URL=url, TELEPY_TOKEN="tpt_test")
        for name in without:
            env.pop(name, None)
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


def check(name, url, args, steps, code, want, never="Esc cancel", menus=1, without=None, env_without=(), home=None, asked=(), not_asked=()):
    """`without`：每一步按鍵之前畫面上都不能有的字。`want` 可以是好幾段字。`menus` = 0：一張清單都沒出現。`env_without`、
    `home`：見 `Console`。`asked` / `not_asked`：伺服器一定被問過、一定沒被問過的路徑（開頭）。回設定資料夾。
    `without`: text the screen must not show before any step's keys. `want` may be several texts. `menus` = 0: no list came
    up at all. `env_without`, `home`: see `Console`. `asked` / `not_asked`: paths (their beginnings) the server must, and
    must not, have been asked for. Returns the settings folder."""
    PATHS.clear()
    console = Console(url, args, env_without, home)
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
    assert (menus == 0 or 0 <= opened < closed) and console.raw.count("\x1b[?1049h") == console.raw.count("\x1b[?1049l") == menus, f"{name}: the other screen: {opened}, {closed}, not {menus} time(s)"
    assert got == code, f"{name}: exit {got}, not {code}"
    # 長的句子照視窗寬度折行：比的時候不看空白。/ A long sentence wraps at the window's width: blanks are not compared.
    flat = "".join(text.split())
    for one in [want] if isinstance(want, str) else want:
        assert "".join(one.split()) in flat, f"{name}: no {one!r} in {text!r}"
    assert never not in text, f"{name}: {text!r}"
    paths = list(PATHS)
    for path in asked:
        assert any(p.startswith(path) for p in paths), f"{name}: the server was never asked for {path}: {paths}"
    for path in not_asked:
        assert not any(p.startswith(path) for p in paths), f"{name}: the server was asked for {path}: {paths}"
    return console.home


def asks_what_was_left_out(url):
    """指令缺了什麼就問（只在主控台上）：`telepy login` 的網址、還沒登入時要不要登入、`telepy rm` / `rejoin` 的通道與做法。
    Unix 的同一件事：picker.rs 的 `login_asks_for_the_address_it_was_not_given`、`a_command_offers_to_sign_in_before_it_starts`、
    `rm_and_rejoin_pick_what_they_were_not_given`。

    What a command asks for when it was left out (on a console only): the address of `telepy login`, whether to sign in
    when there is no sign-in, the tunnel and the way of `telepy rm` / `rejoin`. The same on Unix: those three tests in
    picker.rs."""
    nobody, no_token = ("TELEPY_URL", "TELEPY_TOKEN"), ("TELEPY_TOKEN",)
    address = "Telepy server address"
    # `telepy login` 沒寫網址：問一行；不是網址的再問一次；問到之後印出完整的指令，登入，記住這一台。
    # `telepy login` without an address: one line is asked for; what is no address is asked for again; then the full
    # command is printed, the sign-in made and the server remembered.
    home = check("login asks for the address", url, ["login", "--with-token", "tpt_test"], [(address + " (for example telepy.example.com):", "two words\r"), ("is not a server address", url + "\r")], 0, [f"telepy login {url} --with-token", f"Signed in to {url} as nat"], menus=0, env_without=nobody)
    prefs = pathlib.Path(home, "prefs.json").read_text(encoding="utf-8")
    assert f'"last_server": "{url}"' in prefs, f"the server is not remembered: {prefs}"
    # 下一次：那一台是預設，Enter 就用它。/ The next time that server is the default, and Enter takes it.
    check("login: Enter takes the server it knows", url, ["login", "--with-token", "tpt_test"], [(f"{address} [{url}]:", "\r")], 0, f"Signed in to {url} as nat", menus=0, env_without=nobody, home=home)
    # 還沒登入：指令開始之前先問；答不要就是原本的那句話與結束碼，什麼都沒向伺服器要。
    # Not signed in: asked before the command starts; a no is the sentence and exit code there always were, and nothing is asked of the server.
    question = f"Not signed in to {url}. Sign in now? [Y/n]"
    check("a command offers to sign in first: no", url, ["ls"], [(question, "n\r")], 1, "Not signed in. Run `telepy login", menus=0, env_without=no_token, not_asked=["/api/reverse"])
    # 沒有回答（Windows 的 Ctrl+Z）不是「好」：以前會被當成按了 Enter，接著去登入。/ No answer (Ctrl+Z on Windows) is no yes: it
    # used to be read as Enter, and a sign-in followed.
    check("a command offers to sign in first: no answer", url, ["ls"], [(question, "\x1a\r")], 1, "Not signed in. Run `telepy login", menus=0, env_without=no_token, not_asked=["/api/reverse"])
    # 問題出現之前就按的 Enter 不算回答：算的話就是「好」，會接著去登入、不會以 1 結束。/ An Enter pressed before the question shows is no
    # answer: if it were it would be a yes, a sign-in would follow, and this would not end with 1.
    check("a command offers to sign in first: an early Enter is no answer", url, ["ls"], [(0.0, "\r"), (question, "n\r")], 1, "Not signed in. Run `telepy login", menus=0, env_without=no_token, not_asked=["/api/reverse"])
    # 連伺服器都沒說：先說沒登入，再問網址；沒有回答（Windows 的 Ctrl+Z）= 原本的那句話與結束碼。
    # No server named either: it says so and asks for the address; no answer (Ctrl+Z on Windows) = the sentence and exit code there always were.
    check("a command with no server known asks for the address", url, ["ls"], [(address, "\x1a\r")], 1, "Not signed in. Run `telepy login <url>` first.", menus=0, env_without=nobody)

    LIST["tunnels"] = OWN
    delete, again, ways = "Choose a tunnel to delete", "Choose a tunnel to set up again on its device", "How to set box up again"
    # rm：選了也還要把名稱打一次；打錯就什麼都沒刪。別人的那一條是暗的、寫著原因。
    # rm: a pick still has the name typed; a wrong one deletes nothing. Somebody else's is dimmed and says why.
    check("rm: picked, and the name is still typed", url, ["rm"], [(delete, ""), ("not yours to delete", "\r"), ("Type the tunnel's name (box)", "nope\r")], 1, ["telepy rm box", "nothing was deleted"], asked=["/api/reverse/server/1/delete-check"], not_asked=["/api/reverse/server/keys/"])
    # 名稱是另一條的 id（`rm 1` 照打會被拒絕）：印出來的是它自己的 id，動的是選的那一條。
    # A name that is another tunnel's id (`rm 1` is refused when typed): its own id is printed, and the one picked is the one acted on.
    check("rm: a name that is another tunnel's id is printed as the id", url, ["rm"], [(delete, "\x1b[B"), ("> 1", "\r"), ("Type the tunnel's name (1)", "nope\r")], 1, ["telepy rm 5", "nothing was deleted"], asked=["/api/reverse/server/5/delete-check"], not_asked=["/api/reverse/server/1/", "/api/reverse/server/keys/"])
    check("rm --yes: nobody is asked", url, ["rm", "--yes"], [], 2, "Usage: telepy", menus=0, not_asked=["/api/reverse"])
    # rejoin：通道與做法都選；Enter 選到的做法是 --print。/ rejoin: the tunnel and the way are both picked; Enter lands on --print.
    check("rejoin: the tunnel, then the way", url, ["rejoin"], [(again, ""), ("only its owner can rejoin it", "\r"), (ways, "\r")], 1, "telepy rejoin box --print", menus=2, asked=["/api/reverse/server/1/rejoin"], not_asked=["/api/reverse/server/1/rejoin/run"])
    # 選了 --now：警告之後還要答 y；連按兩下 Enter 也不會重啟通道。/ --now picked: after the warning a y is still wanted; Enter twice restarts nothing.
    check("rejoin --now from the menu: Enter is a no", url, ["rejoin", "box"], [(ways, "--now\r\r"), ("Continue? [y/N]", "\r")], 1, ["telepy rejoin box --now", "Nothing was changed."], not_asked=["/api/reverse/server/1/rejoin"])
    check("rejoin --now from the menu: a y runs it", url, ["rejoin", "--now"], [(again, "\x1b[B"), ("> 1", "\r"), ("Continue? [y/N]", "y\r")], 1, "telepy rejoin 5 --now", asked=["/api/reverse/server/5/rejoin/run"], not_asked=["/api/reverse/server/1/"])
    check("rejoin: Esc at the ways goes back to the tunnels", url, ["rejoin"], [(again, "\r"), (ways, "\x1b"), (again, "\x03")], 130, "", menus=3, not_asked=["/api/reverse/server/1/"])
    # 整行都自己打的：不問，直接做（跟以前一樣）。/ A line typed in full: not asked, it goes ahead (as before).
    check("rejoin box --now typed in full asks nothing", url, ["rejoin", "box", "--now"], [], 1, "", never="Continue?", menus=0, asked=["/api/reverse/server/1/rejoin/run"])
    LIST["tunnels"] = TUNNELS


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
    # 裝置後面的主機：沒有 SSH 的選不了，所以 Enter 落在 nas；印出來的是位址，port 是認出 SSH 的那個。沒掃過的可以試，照名稱篩。
    # The machines behind a device: one without SSH can't be taken, so Enter lands on nas; the address is printed, with the
    # port its SSH was seen on. One that was never scanned may be tried, found by its name.
    behind = "Choose a host behind box to open a shell on"
    check("ssh box/: the machines behind it", url, ["ssh", "box/"], [(behind, "\r")], 1, "telepy ssh box/192.168.1.30:2222")
    check("ssh box/: found by its name", url, ["ssh", "box/"], [(behind, ""), ("SSH not checked", "cam"), ("1 of 3", "\r")], 1, "telepy ssh box/192.168.1.40")
    check("ssh box/: Esc", url, ["ssh", "box/"], [(behind, "\x1b")], 130, "")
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
    asks_what_was_left_out(url)
    uninstall_keeps_what_a_tunnel_reads()
    print("the menus work in a Windows console")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
