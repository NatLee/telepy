"""
在**真的 kasm-browser 容器裡**驗證 session 的隔離(chromium-policy.json):開一個 session,用 DevTools 把它導到會讀到容器
檔案、或接得上別的 session 的網址,確認都被擋;同時確認正常瀏覽、MCP agent 的動作、新分頁照常,WebRTC 不繞過代理,
選檔器不出現,chromium 沒有閃退。單元測試(test_*.py)只能檢查設定檔的內容;「chromium 這個版本實際上擋不擋」只有這裡
量得到——chromium 升版或改 policy / 啟動旗標之後都要跑一次。

    docker build -t telepy-kasm-browser:probe docker/kasm-browser
    docker run -d --rm --name kasm-probe --init --shm-size 1g -e INTERNAL_API_TOKEN=probe \\
        -v "$PWD/docker/kasm-browser/tests:/probe:ro" telepy-kasm-browser:probe
    docker exec kasm-probe python3 /probe/isolation_probe.py     # 結束碼 0 = 全部符合
    docker stop kasm-probe

不需要對外網路:代理(SOCKS5)與測試網頁都由這支程式在容器的 loopback 上起。

Verifies session isolation (chromium-policy.json) **inside a real kasm-browser container**: it opens a session and
drives it over DevTools to addresses that read the container's files or reach another session, and checks they are
refused, while ordinary browsing, the MCP agent's actions and the new tab page still work, WebRTC stays behind the
proxy, no file picker appears and chromium keeps running. The unit tests only read the policy file; whether this
chromium build really refuses something is measured here. Run it after a chromium upgrade or any change to the
policy or the launch flags. No outside network is needed.
"""
import http.server
import json
import os
import socket
import struct
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request

sys.path.insert(0, "/app")
import cdp  # noqa: E402

TOKEN = os.environ.get("INTERNAL_API_TOKEN", "")
PAGE = b"""<!doctype html><title>probe page</title><h1>hello via proxy</h1>
<input type="file" style="position:fixed;left:40px;top:120px;width:300px;height:40px">"""
WEB = "http://127.0.0.1:8000/index.html"
BLOCKED = "net::ERR_BLOCKED_BY_ADMINISTRATOR"

# 一定要被擋的網址。/ Addresses that must be refused.
MUST_BLOCK = [
    "file:///tmp/", "file:///etc/passwd", "file:///proc/self/environ", "file://localhost/tmp/", "file:/tmp/", "File:///tmp/",
    "view-source:file:///etc/passwd", "view-source:" + WEB, "filesystem:file:///tmp/",
    "chrome://inspect", "chrome://inspect/#devices", "chrome:inspect", "CHROME://INSPECT",
    "chrome://extensions", "chrome://flags", "chrome://net-export", "chrome://net-internals", "chrome://version",
    "chrome://downloads", "chrome://policy", "chrome://chrome-urls", "chrome://print", "chrome://tracing", "chrome://webrtc-internals",
    "devtools://devtools/bundled/inspector.html", "chrome-untrusted://terminal/",
]
# 一定要照常打開的。/ Addresses that must keep loading.
MUST_LOAD = [WEB, "chrome://newtab", "chrome://new-tab-page", "chrome://settings", "chrome://history", "chrome://bookmarks", "about:blank", "data:text/html,<h1>ok</h1>"]


class _Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(PAGE)))
        self.end_headers()
        self.wfile.write(PAGE)

    def log_message(self, *a):
        pass


def _pipe(a, b):
    try:
        while True:
            d = a.recv(65536)
            if not d:
                break
            b.sendall(d)
    except OSError:
        pass
    finally:
        for s in (a, b):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass


def _socks_client(c, seen):
    """最小的 SOCKS5 CONNECT。/ A minimal SOCKS5 CONNECT."""
    try:
        _, n = c.recv(2)
        c.recv(n)
        c.sendall(b"\x05\x00")
        _, _, _, atyp = c.recv(4)
        if atyp == 1:
            host = socket.inet_ntoa(c.recv(4))
        elif atyp == 3:
            host = c.recv(c.recv(1)[0]).decode()
        else:
            host = socket.inet_ntop(socket.AF_INET6, c.recv(16))
        port = struct.unpack("!H", c.recv(2))[0]
        seen.append((host, port))
        u = socket.create_connection((host, port), timeout=10)
        c.sendall(b"\x05\x00\x00\x01" + bytes(6))
        threading.Thread(target=_pipe, args=(c, u), daemon=True).start()
        _pipe(u, c)
    except Exception:
        try:
            c.sendall(b"\x05\x05\x00\x01" + bytes(6))
        except OSError:
            pass
    finally:
        c.close()


def _serve_socks(seen):
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("127.0.0.1", 1080))
    s.listen(64)
    while True:
        c, _ = s.accept()
        threading.Thread(target=_socks_client, args=(c, seen), daemon=True).start()


def api(method, path, body=None):
    req = urllib.request.Request(
        "http://127.0.0.1:7000" + path, method=method,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"X-Internal-Token": TOKEN, "Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=90) as r:
            return r.status, json.loads(r.read() or b"{}")
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read() or b"{}")


def target_hrefs(port, match):
    """DevTools 目標裡網址含 `match` 的那些,實際載入的是什麼(被擋的內部頁面會變成 chrome-error://)。
    What the DevTools targets whose URL holds `match` really loaded (a refused internal page is chrome-error://)."""
    out = []
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=5) as r:
        targets = json.loads(r.read())
    for t in targets:
        if match not in t.get("url", ""):
            continue
        ws = cdp.WebSocket(t["webSocketDebuggerUrl"], 10)
        try:
            ws.send(json.dumps({"id": 1, "method": "Runtime.evaluate", "params": {"expression": "location.href", "returnByValue": True}}))
            for _ in range(30):
                msg = json.loads(ws.recv())
                if msg.get("id") == 1:
                    out.append(msg["result"]["result"]["value"])
                    break
        finally:
            ws.close()
    return out


def windows(display):
    env = {**os.environ, "DISPLAY": f":{display}"}
    ids = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", ""], env=env, capture_output=True, text=True).stdout.split()
    names = [subprocess.run(["xdotool", "getwindowname", w], env=env, capture_output=True, text=True).stdout.strip() for w in ids]
    return sorted({n for n in names if n})


def main():
    seen = []
    threading.Thread(target=_serve_socks, args=(seen,), daemon=True).start()
    threading.Thread(target=http.server.ThreadingHTTPServer(("127.0.0.1", 8000), _Page).serve_forever, daemon=True).start()
    failures, notes = [], []

    def check(ok, what):
        (notes if ok else failures).append(what)
        print(("  ok   " if ok else "  FAIL ") + what, flush=True)

    status, s = api("POST", "/sessions", {"proxy": "socks5://127.0.0.1:1080", "geometry": "1280x720", "homepage": WEB})
    if status != 201:
        print("could not start a session:", status, s)
        return 2
    sid, display = s["session_id"], int(s["ws_port"]) - 8443
    port = 9300 + display
    try:
        time.sleep(5)
        c = cdp.Cdp(port, time.time() + 180)

        def go(url, wait=1.0):
            nav = c.call("Page.navigate", {"url": url})
            time.sleep(wait)
            return nav.get("errorText") or "loaded", c.evaluate("location.href")

        for url in MUST_BLOCK:
            err, href = go(url)
            check(err == BLOCKED, f"refused  {url}  ({err})")
        for url in MUST_LOAD:
            err, href = go(url)
            check(err == "loaded" and not href.startswith("chrome-error:"), f"loads    {url}  ({err})")
        check(("127.0.0.1", 8000) in seen, "the page was fetched through the SOCKS proxy (loopback included)")

        # 瀏覽器自己的介面元件是內部網頁(chrome://*.top-chrome):擋 chrome:// 不能連它們一起擋掉。
        # 在網址列打字 → 下拉建議;Ctrl+Shift+A → 分頁搜尋;F12 → 不能開出 DevTools。
        # The browser's own UI surfaces are internal pages (chrome://*.top-chrome): blocking chrome:// must spare them.
        xenv = {**os.environ, "DISPLAY": f":{display}"}
        go(WEB)
        subprocess.run(["xdotool", "key", "ctrl+l"], env=xenv)
        time.sleep(0.4)
        subprocess.run(["xdotool", "type", "--delay", "60", "127.0.0.1:8000/in"], env=xenv)
        time.sleep(1.5)
        popup = target_hrefs(port, "omnibox-popup.top-chrome")
        check(bool(popup) and all(h.startswith("chrome://omnibox-popup.top-chrome") for h in popup), f"the address bar's suggestions still render ({popup})")
        subprocess.run(["xdotool", "key", "Escape", "Escape"], env=xenv)
        subprocess.run(["xdotool", "key", "ctrl+shift+a"], env=xenv)
        time.sleep(2)
        search = target_hrefs(port, "tab-search")
        check(bool(search) and all(h.startswith("chrome://tab-search.top-chrome") for h in search), f"tab search still renders ({search})")
        subprocess.run(["xdotool", "key", "Escape"], env=xenv)
        subprocess.run(["xdotool", "key", "F12"], env=xenv)
        time.sleep(2.5)
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=5) as r:
            dev = [t.get("url", "")[:60] for t in json.loads(r.read()) if t.get("url", "").startswith("devtools://")]
        check(not dev, f"F12 opens no DevTools ({dev})")

        # WebRTC:不能有任何不經代理的 UDP candidate(預設值下會有 host 與 srflx,後者帶伺服器的公網 IP)。
        # WebRTC: no UDP candidate outside the proxy (the default yields host and srflx ones, the latter the server's public IP).
        go(WEB)
        c.call("Runtime.evaluate", {"expression": (
            "window.__c=[];(async()=>{const p=new RTCPeerConnection({iceServers:[{urls:'stun:stun.l.google.com:19302'}]});"
            "p.createDataChannel('x');p.onicecandidate=e=>{if(e.candidate)window.__c.push(e.candidate.candidate)};"
            "await p.setLocalDescription(await p.createOffer())})()")})
        time.sleep(3.5)
        candidates = json.loads(c.evaluate("JSON.stringify(window.__c)"))
        check(not any(" udp " in x.lower() for x in candidates), f"WebRTC offers no UDP candidate ({len(candidates)} candidates)")

        # 選檔器:對 <input type=file> 送一次真的點擊,不能冒出新視窗。/ The file picker: a real click must open no window.
        before = windows(display)
        for kind in ("mousePressed", "mouseReleased"):
            c.call("Input.dispatchMouseEvent", {"type": kind, "x": 120, "y": 140, "button": "left", "clickCount": 1})
        time.sleep(2.5)
        new = [w for w in windows(display) if w not in before]
        check(not new, f"no file picker window ({new})")
        subprocess.run(["xdotool", "key", "Escape"], env={**os.environ, "DISPLAY": f":{display}"})
        c.close()

        # MCP agent 走的那條:session-manager 的 /cdp 動作。/ The path MCP agents use: the session manager's /cdp actions.
        st, r = api("POST", f"/sessions/{sid}/cdp", {"action": "navigate", "url": WEB})
        check(st == 200 and r.get("title") == "probe page", f"agent navigate works ({st})")
        st, r = api("POST", f"/sessions/{sid}/cdp", {"action": "read"})
        check(st == 200 and "hello via proxy" in r.get("text", ""), f"agent read works ({st})")
        st, r = api("POST", f"/sessions/{sid}/cdp", {"action": "navigate", "url": "file:///etc/passwd"})
        check(st == 422, f"agent navigate refuses file: ({st})")

        # 每個 session 的畫面(KasmVNC 的 WebSocket)要帳密:用後端轉接的同一組握手標頭,對的密碼接得上(101),
        # 不帶或帶錯都是 401。對的先試——KasmVNC 連續幾次密碼錯誤後會暫時擋掉那個來源。
        # A session's display (KasmVNC's WebSocket) demands credentials: with the backend relay's own handshake
        # headers the right password connects (101) and none or a wrong one gets 401. The right one goes first,
        # since KasmVNC blocks a source for a while after a few wrong passwords.
        import base64
        import session_manager as sm
        password = sm.vnc_password(os.environ.get("KASM_WS_PASSWORD", ""), TOKEN) or sm.DEFAULT_VNC_PASSWORD
        user = os.environ.get("KASM_WS_USER", "") or sm.DEFAULT_VNC_USER

        def display_handshake(cred):
            sock = socket.create_connection(("127.0.0.1", 8443 + display), timeout=10)
            lines = ["GET /websockify HTTP/1.1", f"Host: 127.0.0.1:{8443 + display}", "Upgrade: websocket", "Connection: Upgrade",
                     "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==", "Sec-WebSocket-Version: 13", "Sec-WebSocket-Protocol: binary", "Sec-WebSocket-Origin: http://127.0.0.1"]
            if cred:
                lines.append("Authorization: Basic " + base64.b64encode(cred.encode()).decode())
            sock.sendall(("\r\n".join(lines) + "\r\n\r\n").encode())
            try:
                return sock.recv(64).split(b"\r\n")[0].decode(errors="replace")
            finally:
                sock.close()

        check(" 101 " in display_handshake(f"{user}:{password}") + " ", "the display accepts the backend's credentials")
        check(" 401 " in display_handshake(None) + " ", "the display refuses a connection without credentials")
        if password != sm.DEFAULT_VNC_PASSWORD:
            check(" 401 " in display_handshake(f"{user}:{sm.DEFAULT_VNC_PASSWORD}") + " ", "the display refuses the build-time default password")
        check(" 401 " in display_handshake(f"{user}:not-the-password") + " ", "the display refuses a wrong password")

        time.sleep(10)
        alive = subprocess.run(["pgrep", "-fc", "chromium.*--type=renderer"], capture_output=True, text=True).stdout.strip()
        check(alive.isdigit() and int(alive) > 0, f"chromium is still running ({alive} renderers)")
    finally:
        api("DELETE", "/sessions/" + sid)
    print(f"\n{len(notes)} ok, {len(failures)} failed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
