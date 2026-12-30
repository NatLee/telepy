"""`telepy vpn` 把 IPv6 收進來拒絕掉（`--block-v6`，`src/cli/src/vpn_engine/run_loop.rs` 的 `take_v6`），在真的 Windows 上：
它說的那一行「IPv6 …」要是真的。問的是 Windows 自己：往 IPv6 網際網路的路走哪張網卡、連一次 TCP 多快被拒絕、
這台電腦會用哪個位址出去。
用法：python vpnv6.py <telepy.exe> <情況>[,<情況>…] [--old <舊版 telepy.exe>] [--everything] [--rounds N]（系統管理員；只用標準函式庫）。
直接跑有管理員權限的那一半（`telepy _vpn --control …`，這支程式扮演啟動它的 `telepy vpn`）：不必有伺服器與裝置，
IPv4 只導 198.51.100.0/24（文件用的網段），跑這個測試的電腦自己還要連網。`--everything` 才導全部（拋棄式的機器上用）。

`telepy vpn` taking IPv6 in and refusing it (`--block-v6`, `take_v6` in `src/cli/src/vpn_engine/run_loop.rs`) on a real
Windows: the "IPv6 …" line it says has to be true. Windows itself is asked: which adapter the way to the IPv6 internet
goes by, how fast one TCP connection is refused, and which address this computer would leave from.
Usage: python vpnv6.py <telepy.exe> <case>[,<case>…] [--old <an older telepy.exe>] [--everything] [--rounds N] (as
administrator; the standard library only). It runs the half with admin rights by itself (`telepy _vpn --control …`, with
this program in the place of the `telepy vpn` that starts it): no server and no device, and only 198.51.100.0/24 (a
network for documentation) is routed over IPv4, because the machine running this needs its own. `--everything` routes
all of it (for a machine that is thrown away).

情況 / The cases:
  plain    這台電腦原本的樣子。/ The computer as it is.
  way-out  真的網卡先有一條往 IPv6 的路（一個位址加一條預設路由）：收進來之後要走虛擬網卡，連線馬上被拒絕。
           The real adapter first gets a way to IPv6 (an address and a default route): once taken in, it goes by the
           VPN's adapter and a connection is refused at once.
  unbound  真的網卡都關掉 IPv6（網卡內容裡取消勾選）。/ IPv6 unticked on every real adapter.
  off      整台電腦關掉 IPv6（登錄檔 DisabledComponents = 0xFF，重開機之後）：VPN 要起來，而且不說「拒絕」。
           IPv6 turned off for the whole computer (registry DisabledComponents = 0xFF, after a restart): the VPN has to
           come up, and not say "refused".
"""

import json
import os
import pathlib
import socket
import subprocess
import sys
import tempfile
import threading
import time

NET = "198.51.100.0/24"
OUTSIDE = "2001:4860:4860::8888"  # `vpn::V6_OUTSIDE`
ADAPTER = "telepy"
WAY_OUT = "fd77:7465:6c65::2"  # 給真的網卡的位址：私有的那一段，Windows 不會因此改走 IPv6 連 GitHub。/ For the real adapter: a private range, so Windows does not start reaching GitHub over IPv6.
REFUSED, ABSENT, AROUND, KEPT = "refused while it runs", "no way out over IPv6", "could not be taken into the VPN", "stays on your own network (--keep-ipv6)"
STATE = (
    "[Console]::OutputEncoding = [Text.Encoding]::UTF8; $ErrorActionPreference = 'SilentlyContinue';"
    f"$r = try {{ Find-NetRoute -RemoteIPAddress {OUTSIDE} -ErrorAction Stop | Select-Object -First 1 }} catch {{ $null }};"
    "@{ via = \"$($r.InterfaceAlias)\"; from = \"$($r.IPAddress)\";"
    " halves = @(Get-NetRoute -AddressFamily IPv6 | Where-Object { $_.DestinationPrefix -in '::/1', '8000::/1' } | ForEach-Object { \"$($_.DestinationPrefix) $($_.InterfaceAlias)\" });"
    f" v4 = @(Get-NetRoute -DestinationPrefix {NET} | ForEach-Object {{ \"$($_.InterfaceAlias)\" }});"
    f" adapter = @(Get-NetAdapter -Name {ADAPTER} | ForEach-Object {{ \"$($_.Status)\" }});"
    f" bound = @(Get-NetAdapterBinding -Name {ADAPTER} -ComponentID ms_tcpip6 | ForEach-Object {{ \"$($_.Enabled)\" }});"
    " v6 = @(Get-NetIPAddress -AddressFamily IPv6 | Where-Object { $_.InterfaceAlias -notmatch 'Loopback' } | ForEach-Object { \"$($_.InterfaceAlias) $($_.IPAddress) $($_.AddressState)\" })"
    " } | ConvertTo-Json -Compress"
)


def ps(script, check=True):
    done = subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script], capture_output=True, stdin=subprocess.DEVNULL, timeout=120)
    out, err = done.stdout.decode("utf-8", "replace").strip(), done.stderr.decode("utf-8", "replace").strip()
    if check and done.returncode:
        raise AssertionError(f"PowerShell exit {done.returncode}: {script}\n{out}\n{err}")
    return out


def state():
    got = json.loads(ps(STATE))
    return {k: (v if isinstance(v, str) else [x for x in (v or [])]) for k, v in got.items()}


def source():
    """`v6_source` 問的同一件事：現在往 IPv6 網際網路會用哪個位址。/ What `v6_source` asks: the address the IPv6 internet would be reached from now."""
    try:
        with socket.socket(socket.AF_INET6, socket.SOCK_DGRAM) as s:
            s.connect((OUTSIDE, 53))
            address = s.getsockname()[0]
            # 出不了自己那條線的位址不算有路出去（`vpn::v6_leaves`）。/ An address that can't leave its own link is no way out (`vpn::v6_leaves`).
            return f"none (only {address})" if address.lower().startswith(("fe8", "fe9", "fea", "feb")) or address in ("::", "::1") else address
    except OSError as e:
        return f"none ({e.winerror or e.errno})"


def tcp():
    """連一次 IPv6 的 TCP：怎麼結束、花多久。/ One TCP connection over IPv6: how it ended and how long it took."""
    began = time.time()
    try:
        with socket.socket(socket.AF_INET6, socket.SOCK_STREAM) as s:
            s.settimeout(8)
            s.connect((OUTSIDE, 443))
            how = "connected"
    except ConnectionRefusedError:
        how = "refused"
    except socket.timeout:
        how = "timed out"
    except OSError as e:
        how = f"no route ({e.winerror or e.errno})"
    return how, int((time.time() - began) * 1000)


class Vpn:
    """有管理員權限的那一半，接在這支程式開的線上（`vpn_link::serve`：先送通行碼，再一行一行送輸出，錯誤那行以 \\x01 開頭）。
    The half with admin rights, on a line this program opened (`vpn_link::serve`: the token first, then its output line
    by line, an error line starting with \\x01)."""

    def __init__(self, telepy, block=True, everything=False):
        self.lines, self.error, self.closed, self.code = [], None, False, None
        control = socket.create_server(("127.0.0.1", 0))
        self.socks = socket.create_server(("127.0.0.1", 0))  # 沒有人用，只是要有人在聽。/ Used by nobody; somebody has to listen.
        token = os.urandom(32)
        file = pathlib.Path(tempfile.mkdtemp()) / "token"
        file.write_bytes(token)
        argv = [telepy, "_vpn", "--socks", f"127.0.0.1:{self.socks.getsockname()[1]}", "--owner", str(os.getpid()), "--net", "0.0.0.0/0" if everything else NET]
        argv += ["--block-v6"] if block else []
        argv += ["--control", f"127.0.0.1:{control.getsockname()[1]}", "--control-token", str(file)]
        self.proc = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        control.settimeout(60)
        try:
            self.line, _ = control.accept()
        except socket.timeout:
            self.proc.kill()
            raise AssertionError(f"the half with admin rights never connected back: {self.proc.communicate()[0].decode('utf-8', 'replace')}")
        finally:
            control.close()
        self.line.settimeout(30)
        got = b""
        while len(got) < len(token):
            got += self.line.recv(len(token) - len(got)) or b"\0" * len(token)
        assert got == token, "the half with admin rights sent another token"
        self.line.settimeout(None)
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        rest = b""
        while True:
            try:
                data = self.line.recv(4096)
            except OSError:
                data = b""
            if not data:
                self.closed = True
                return
            rest += data
            *whole, rest = rest.split(b"\n")
            for raw in whole:
                text = raw.decode("utf-8", "replace").rstrip("\r")
                if text.startswith("\x01"):
                    self.error = text[1:]
                else:
                    self.lines.append(text)

    def text(self):
        return "\n".join(self.lines)

    def up(self, seconds=90):
        """起來了沒有：True，或 False = 它回報錯誤 / 自己結束了。/ Whether it came up: True, or False = it reported an error or ended by itself."""
        end = time.time() + seconds
        while time.time() < end:
            if "Press Ctrl-C to stop." in self.text():
                return True
            if self.error or self.closed:
                return False
            time.sleep(0.05)
        raise AssertionError(f"neither up nor ended after {seconds} s:\n{self.text()}")

    def says(self):
        for line in self.lines:
            if line.strip().startswith("IPv6"):
                return line.strip()
        return ""

    def stop(self):
        """關掉寫入端 = 請它收工（`vpn_link::drive` 的作法），等它關線、程式結束。/ Closing the writing end asks it to stop (as `vpn_link::drive` does); then it closes the line and ends."""
        if self.code is not None:
            return self.code
        try:
            self.line.shutdown(socket.SHUT_WR)
        except OSError:
            pass
        end = time.time() + 40
        while not self.closed and time.time() < end:
            time.sleep(0.05)
        try:
            self.code = self.proc.wait(timeout=20)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.code = "killed: it did not end"
        self.socks.close()
        self.line.close()
        return self.code


def real_adapter():
    return int(ps("(Get-NetRoute -DestinationPrefix 0.0.0.0/0 | Sort-Object RouteMetric, InterfaceMetric | Select-Object -First 1).InterfaceIndex"))


def give_way_out(index):
    ps(f"netsh interface ipv6 add address interface={index} address={WAY_OUT}/64 store=active; netsh interface ipv6 add route prefix=::/0 interface={index} nexthop=fe80::1 store=active")
    end = time.time() + 20
    while source() != WAY_OUT and time.time() < end:  # 位址要先過重複檢查。/ The address has to pass duplicate detection first.
        time.sleep(0.3)
    assert source() == WAY_OUT, f"the real adapter got no way out over IPv6: {source()} {state()}"


def take_way_out(index):
    ps(f"netsh interface ipv6 delete route prefix=::/0 interface={index} nexthop=fe80::1 store=active; netsh interface ipv6 delete address interface={index} address={WAY_OUT} store=active", check=False)


def one(telepy, case, everything, block=True):
    """一輪：起來、核對那一行、收工、核對什麼都沒留下。回傳 (記下來的一行, 哪裡不對)。
    One round: up, the line checked, stopped, nothing left checked. Returns (the line to record, what is wrong)."""
    before, wrong = source(), []
    began = time.time()
    vpn = Vpn(telepy, block, everything)
    try:
        came_up = vpn.up()
        took = int((time.time() - began) * 1000)
        if not came_up:
            code = vpn.stop()
            return f"did not come up after {took} ms (exit {code}): {vpn.error or vpn.text()}", ["it did not come up"]
        time.sleep(2.5)  # 新位址的重複檢查。/ The new address's duplicate detection.
        said, now, src, (how, ms) = vpn.says(), state(), source(), tcp()
        kind = next((k for k in (REFUSED, ABSENT, AROUND) if k in said), "")
        # 那一行說的，要跟 Windows 說的一樣。/ What the line says has to be what Windows says.
        if not block:
            # 沒有要它收 IPv6：指定網段時什麼都不說；全部流量時說「留在你自己的網路」，這台電腦根本沒有 IPv6 可以出去的話，說的是沒有。
            # Not asked to take IPv6 in: nothing with a named network; with everything "stays on your own network", or, on a computer with no way out over IPv6 at all, that there is none.
            kept = ABSENT if src.startswith("none") else KEPT
            wrong += [] if (kept in said if everything else not said) else [f"says {said!r} where IPv6 was left alone and this computer would leave from {src}"]
        elif kind == REFUSED:
            wrong += [] if now["via"] == ADAPTER else [f"says refused, but the way to {OUTSIDE} goes by {now['via'] or 'nothing'}"]
            wrong += [] if sorted(now["halves"]) == [f"8000::/1 {ADAPTER}", f"::/1 {ADAPTER}"] else [f"says refused, but the two halves of IPv6 go by {now['halves']}"]
            wrong += [] if how == "refused" and ms < 3000 else [f"says refused, but a connection {how} after {ms} ms"]
        elif kind == ABSENT:
            wrong += [] if src.startswith("none") else [f"says no way out, but this computer would leave from {src}"]
            wrong += [] if how != "connected" else ["says no way out, but a connection went through"]
        elif kind == AROUND:
            wrong += [] if not src.startswith("none") else ["says it could not be taken in, but there is no way out at all"]
        else:
            wrong += [f"no IPv6 line: {vpn.text()!r}"]
        # 各個情況自己該有的結果。/ What each case has to come to.
        if block and case == "way-out":
            wrong += [] if kind == REFUSED and how == "refused" else [f"with a way out it has to be refused at once: {said!r}, a connection {how} after {ms} ms"]
        if block and case == "off":
            wrong += [] if kind == ABSENT else [f"with IPv6 turned off there is nothing to refuse and nothing that leaves: {said!r}"]
        wrong += [] if now["v4"] == [ADAPTER] or everything else [f"the route to {NET} goes by {now['v4']}"]
        record = f"up after {took} ms; source before {before}; says {said or '(nothing)'!r}; way by {now['via'] or '-'}; source now {src}; TCP {how} in {ms} ms; halves {now['halves']}; adapter IPv6 ticked {now['bound']}"
    finally:
        code = vpn.stop()
    after = state()
    wrong += [] if code == 0 else [f"exit {code}"]
    wrong += [] if vpn.lines and vpn.lines[-1].strip() == "VPN down." else [f"the last line is {vpn.lines[-1] if vpn.lines else ''!r}, not VPN down."]
    wrong += [] if not vpn.error else [f"error: {vpn.error}"]
    wrong += [] if not after["halves"] and not after["v4"] and not after["adapter"] else [f"left behind: {after['halves']} {after['v4']} {after['adapter']}"]
    return record, wrong


def main():
    args = sys.argv[1:]
    telepy, cases = str(pathlib.Path(args[0]).resolve()), args[1].split(",")
    old = str(pathlib.Path(args[args.index("--old") + 1]).resolve()) if "--old" in args else None
    rounds = int(args[args.index("--rounds") + 1]) if "--rounds" in args else 3
    everything = "--everything" in args
    failed = 0
    print(f"this computer: source {source()}; {json.dumps(state())}", flush=True)
    # 先看它在這台電腦上跑不跑得起來：少了它要的 DLL 的話，後面每一輪都只會是「沒有連回來」。
    # First whether it starts on this computer at all: short of a DLL it needs, every round below would only say "never connected back".
    for exe in filter(None, [telepy, old]):
        try:
            ran = subprocess.run([exe, "--version"], capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
            print(f"{exe} --version: exit {ran.returncode & 0xFFFFFFFF:#x} {ran.stdout.decode('utf-8', 'replace').strip()!r}", flush=True)
            assert ran.returncode == 0 or exe == old, f"{exe} does not start here"
        except subprocess.TimeoutExpired:
            print(f"{exe} --version: no end after 30 s", flush=True)
            assert exe == old, f"{exe} does not start here"

    def run(case, name, exe, block, must_fail=None):
        nonlocal failed
        for i in range(rounds):
            try:
                record, wrong = one(exe, case, everything, block)
            except Exception as e:  # noqa: BLE001 一輪壞了，其他輪照跑。/ One round broken; the others still run.
                record, wrong = "", [f"{type(e).__name__}: {e}"]
            if must_fail is not None:
                # 舊版：要的是「以前真的起不來」，沒起來才是預期的。/ The older one: the question is whether it really did not come up before.
                came_up = record.startswith("up after")
                verdict = "came up (so the fault is not shown here)" if came_up else "did not come up, as the fix says it did not"
                print(f"{case:8} {name:22} round {i + 1}: {verdict}; {record or wrong}", flush=True)
                continue
            failed += bool(wrong)
            print(f"{case:8} {name:22} round {i + 1}: {'ok' if not wrong else 'WRONG: ' + '; '.join(wrong)}; {record}", flush=True)

    for case in cases:
        # 本來就有路出去的電腦不必給它一條，收工時也就沒有東西要拿掉。/ A computer that has a way out already is given none, and then nothing is taken away at the end.
        index = real_adapter() if case == "way-out" and source().startswith("none") else None
        # 原本就沒勾的不去勾它：只還原這裡取消的那幾張。/ One that was unticked already stays so: only those unticked here are ticked again.
        ticked = ps("(Get-NetAdapterBinding -ComponentID ms_tcpip6 | Where-Object Enabled | ForEach-Object { \"'$($_.Name)'\" }) -join ','") if case == "unbound" else ""
        try:
            if index is not None:
                give_way_out(index)
            if case == "unbound":
                if ticked:
                    ps(f"Disable-NetAdapterBinding -Name {ticked} -ComponentID ms_tcpip6")
                left = state()["v6"]
                assert not left, f"IPv6 is still on some adapter, so this case would only repeat the first: {left}"
            print(f"--- {case}: source {source()}", flush=True)
            if old and case == "off":
                run(case, "older, a named network", old, False, must_fail=True)
                run(case, "older, IPv6 taken in", old, True, must_fail=True)
            if case == "off":
                run(case, "a named network", telepy, False)
            # `--keep-ipv6` 在有路出去的電腦上：說的要是「留在你自己的網路」，不是「沒有路」。/ `--keep-ipv6` on a computer with a way out: it has to say "stays on your own network", not that there is none.
            if case == "way-out" and everything:
                run(case, "IPv6 left alone", telepy, False)
            run(case, "IPv6 taken in", telepy, True)
        finally:
            if index is not None:
                take_way_out(index)
            if case == "unbound" and ticked:
                ps(f"Enable-NetAdapterBinding -Name {ticked} -ComponentID ms_tcpip6", check=False)
    print(f"{failed} wrong", flush=True)
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
