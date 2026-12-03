#!/usr/bin/env python3
"""
kasm-browser session-manager —— 跑在共用 kasm-browser 容器內的小型 HTTP API。

每個 remote-browser session,backend(services/kasm_client.py)POST /sessions 進來,這裡就:
  1. 配一個 X display 號 N 與 websocket 埠(ws_base + N,對齊 KasmVNC 的 auto = 8443 + display),
  2. 起 KasmVNC 的 Xkasmvnc :N(SecurityTypes None、web 層 Basic Auth 開著、websocketPort N;TLS 由
     /etc/kasmvnc/kasmvnc.yaml 的 network.ssl.require_ssl:false 關掉,對內網開純 ws),
  3. 起視窗管理員(openbox)與 chromium(DISPLAY=:N,--proxy-server=該 session 的 SOCKS,
     首頁 Google、反自動化偵測旗標、**每 session 專屬的臨時設定檔**——session 結束即刪,
     不保留歷史;也避免 Chromium SingletonLock 讓並發 session 互相搶佔),
  4. 回 { session_id, ws_port }。

之後 Django 的 RemoteBrowserConsumer 會把 kasm-browser:<ws_port> 這條 **WebSocket**(KasmVNC 的
web-native 傳輸)中繼到既有的 /ws,前端用 KasmVNC 自家的 web client 呈現。DELETE /sessions/<id>
收掉該 session 的所有行程。

為什麼是 WebSocket 而不是 raw-RFB TCP:KasmVNC 已脫離 RFB 規範,**只開 websocket、不開傳統
raw-RFB TCP 埠**,且它的 web client 是 fork 過、baked 在它 server 裡的 noVNC —— 一般 noVNC/VNC
viewer 連不上。因此橋接層改成 WS↔WS,前端改用 KasmVNC 的 client(見 docs/remote-browser.md)。

設計要點:
  - 不需 docker.sock:只是在「一顆長命容器」內起/停行程,不做容器編排。
  - 只在 telepy-network 內、X-Internal-Token(= INTERNAL_API_TOKEN)保護,絕不對外 publish。
  - 啟動指令用環境變數樣板化(VNC_CMD/WM_CMD/BROWSER_CMD),方便依 KasmVNC 版本/旗標微調而不改碼:
    若某旗標你的 KasmVNC build 不吃,直接用 env 覆寫 VNC_CMD 即可(auto ws 埠仍是 8443+display)。
  - 每個 session 的行程都開新 process group(start_new_session),停止時整組 kill,確保 chromium
    的子行程一起收掉。
只用標準函式庫,可獨立於 Django 執行與測試。
"""
import os
import sys
import json
import time
import uuid
import shlex
import shutil
import signal
import socket
import hashlib
import hmac
import logging
import re
import tempfile
import threading
import subprocess
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import cdp

logging.basicConfig(level=logging.INFO, format="%(asctime)s [session-manager] %(message)s")
logger = logging.getLogger("session_manager")

# KasmVNC 的 X server 二進位是 Xkasmvnc(不是 TigerVNC 的 Xvnc);用 {vnc_bin} 佔位,實際名稱由
# _resolve_vnc_bin() 於啟動時偵測(可用 VNC_SERVER_BIN 覆寫)。
# 旗標說明:
#   -SecurityTypes None       RFB 層免驗證(驗證改由 Django 的 JWT+權限)。
#   (不加 -disableBasicAuth)  web 層的 Basic Auth 要開著:Xkasmvnc 聽在容器的所有介面上,這組帳密是別的容器與每個
#                             session 的畫面之間唯一的一道門。這個旗標在 KasmVNC 1.4.0 是有效的(實測:加了之後不帶
#                             帳密、帶錯的帳密都回 200),以前一直加著,等於沒有驗證。backend 連線時本來就帶帳密。
#                             Basic auth stays on: this pair is the only thing between other containers and a session's
#                             display. The flag does work on KasmVNC 1.4.0 (measured: with it, no or wrong credentials
#                             got 200), and it used to be passed, which meant no authentication at all.
#   -KasmPasswordFile <path>  **固定路徑**的 Basic Auth 密碼檔;不設會用 ${HOME}/.kasmpasswd,而 PID1
#                             的 HOME 在容器內未必是 build 時的 /root → 會找不到使用者、一律 401。
#   -websocketPort {ws_port}  每個 session 專屬的 websocket 埠。
#   -httpd <dir>              serve KasmVNC 內建 web client;同時確保 /websockify 這類 ws 端點有註冊。
#   -interface 0.0.0.0        聽在所有介面,讓 backend 經 telepy-network 連得到。
#   TLS:Xkasmvnc 的 -sslOnly 預設關 → 內網是純 ws(不需 wss)。
DEFAULT_VNC_CMD = (
    "{vnc_bin} :{display} -geometry {geometry} -depth 24 -SecurityTypes None "
    "-KasmPasswordFile {kasm_password_file} "
    "-websocketPort {ws_port} -httpd {httpd_dir} -interface 0.0.0.0 -desktop telepy"
)
# openbox 讀自訂設定(Dockerfile 於 build 時由預設 rc.xml 併入 applications 規則):對所有視窗
# <decor>no</decor>(移除標題列 —— 使用者看到的「一排寫 chrome 的字」)+ <maximized>true</maximized>
# (真正填滿整個 display;chromium 自己的 --start-maximized 實測只給 1050x700、留邊)。
DEFAULT_WM_CMD = "openbox --config-file /app/openbox-rc.xml"
# 瀏覽器指令:
#   {homepage}      首頁(預設 Google;env REMOTE_BROWSER_HOMEPAGE 可改)。
#   {profile_flag}  --user-data-dir=<每 session 專屬臨時目錄>(見 _make_profile_dir;session 停止
#                   即整個刪除 → 不保留歷史/cookie)。**必須每 session 一個目錄**:共用目錄(或
#                   不給 → chromium 用 ~/.config/chromium)會踩 SingletonLock,第二個 session 的
#                   chromium 只會「Opening in existing browser session」把分頁開到第一個 session
#                   的桌面上然後退出,連鎖把兩邊都弄壞。
#   {lang}          介面語系與 Accept-Language(反爬蟲:見 _accept_lang —— **必須傳乾淨語言標籤、
#                   不能帶 q-value**,否則 q 值會洩進 navigator.languages 並讓 Accept-Language
#                   header 疊出雙重 q(zh;q=0.9;q=0.8),兩者都是鐵板釘釘的機器人特徵)。
#   --disable-blink-features=AutomationControlled  移除 navigator.webdriver 之類的自動化訊號。
#   --no-sandbox    容器內以 root 跑 chromium 的必要之惡:Docker 預設 seccomp 擋掉 unprivileged
#                   userns(實測 unshare -U → EPERM),setuid sandbox helper 也缺對應 capability;
#                   要開真 sandbox 得在 compose 掛自訂 seccomp profile。隔離邊界=容器。
#   --test-type     壓掉「You are using an unsupported command-line flag: --no-sandbox」的黃色警告列。
#                   實測:有/無此旗標的 JS 指紋(webdriver/chrome/languages/plugins/vendor)完全相同,
#                   且警告列是 chromium 自家 UI、網頁看不到 → 對反爬蟲零影響,純觀感。
#   --enable-unsafe-swiftshader
#                   **反爬蟲**:容器無 GPU,headed chromium 在無 GPU 的 X display 上 GPU 初始化失敗 →
#                   `canvas.getContext("webgl")` 回 **null**(實測)。「完全沒有 WebGL」是強烈的機器人
#                   特徵(YouTube 的「登入確認你不是機器人」等會查)。此旗標**只**允許 WebGL context
#                   回退到 SwiftShader 軟體渲染 → WebGL 正常,而**不動合成器/影片路徑**。
#                   **切勿再加 `--use-gl=angle --use-angle=swiftshader`**:那會把整個 GL 合成器也強制走
#                   SwiftShader,實測連 640x480 影片都開始掉幀(YouTube 720p/1080p 會嚴重到播不動)。
#                   實測(真 VP9 解碼):forced-swiftshader 掉 4 幀、unsafe-only 與 baseline 皆掉 0 幀,
#                   且 unsafe-only 的 WebGL 一樣正常。詳見 docs/remote-browser.md。
# 注意:此瀏覽器是「真人透過 VNC 操作」且**經由目標機器出口 IP**(ssh -D),本身已是最強的反偵測
# 條件;這裡的旗標是加分。**主宰因素是出口 IP 的信譽**:目標機若是資料中心/雲端 IP,YouTube 仍會
# 擋(與瀏覽器指紋無關);且設定檔每 session 全新、無 cookie 信任累積(privacy 取捨)。詳見 docs。
#   {cdp_flag}      --remote-debugging-port=<CDP_BASE + display>:MCP agent 經 session-manager 操作這顆瀏覽器
#                   (cdp.py)。DevTools 只聽在容器內的 127.0.0.1(chromium 預設),backend 從不直接碰 CDP,
#                   只呼叫 session-manager 的 POST /sessions/<id>/cdp(X-Internal-Token)。
#                   The DevTools port for MCP agents; loopback inside the container only.
#   (無 --no-first-run)
#                   **Chromium 150(Debian bookworm 2026-07 安全更新)帶 --no-first-run 會在啟動
#                   ~1 秒內無聲 SIGTRAP(exit 133,--v=1 也沒有 FATAL 訊息)**,任何 profile 狀態
#                   都會炸(sentinel 預建也擋不住;旗標二分法釘死是這一支)。實測拿掉後:全新
#                   profile 與 watchdog 重啟都穩定,且 Debian build 本來就不出 first-run 精靈
#                   (唯一視窗就是瀏覽器本體)→ 這支旗標在本容器是「零效益、純致命」,勿加回。
#   --proxy-bypass-list='<-loopback>'
#                   **讓 localhost / 127.0.0.1 / ::1 / *.localhost 也走 --proxy-server 的 SOCKS
#                   (= 目標機器出口),而非 chromium 內建的「loopback 一律直連」預設。** 少了這旗標,
#                   使用者在代理瀏覽器輸入 http://localhost:PORT 會被 chromium **直連**到 kasm-browser
#                   容器自己的 loopback(什麼服務都沒有)→ 回報「代理瀏覽器不能完全以目標機身分訪問,
#                   連 localhost 都連不到」。`<-loopback>` 是 chromium 專門用來「**移除**內建 loopback
#                   bypass 規則」的特殊 token;移除後 loopback 目的地改由 ssh -D 送到目標機、connect
#                   其本機服務(這條 ssh -D 的出口就是目標機 sshd,127.0.0.1 = 目標機自己)。
#                   **單引號必留:整條 BROWSER_CMD 最後經 open-browser.sh 的 `sh -c "$BROWSER_CMD"`
#                   二次解析,`<`/`>` 不引起來會被 shell 當成重導向 metacharacter。** 一般外網瀏覽照走
#                   proxy(出口 IP)不變;`<-loopback>` 移除的是 chromium 對 loopback **與 link-local**
#                   (localhost/127.0.0.1/8/::1/*.localhost 及 169.254/16、fe80::/10)的隱含 bypass,故
#                   這些「本地位址」一併改走 proxy → 目標機網路(對本用途無害,正合「以目標機身分」訪問);
#                   VNC 傳輸是 Xkasmvnc 自家 websocket(與 chromium 網路層無關)也完全不受影響。
DEFAULT_BROWSER_CMD = (
    "chromium --no-sandbox --test-type --no-default-browser-check "
    "--disable-dev-shm-usage --disable-features=TranslateUI "
    "--enable-unsafe-swiftshader "
    "--disable-blink-features=AutomationControlled "
    "--lang={lang} --accept-lang={accept_lang} {profile_flag} "
    "--proxy-server={proxy} --proxy-bypass-list='<-loopback>' "
    "{cdp_flag} --start-maximized {homepage}"
)
# 瀏覽器重啟策略:
#   - 視窗被縮小/關掉但 chromium「行程」還在(background mode)→ 不打擾,由使用者點 tint2
#     面板捷徑還原/重開(open-browser.sh 冪等處理)。
#   - chromium 行程**完全消失**(崩潰、被關到整個退出)→ watchdog 自動重開(見 _watchdog_tick)。
#     實測有使用者回到 session 只看到空桌面(chromium 23:16 就沒了)、以為整個功能壞掉 ——
#     proxy browser session 的意義就是那顆瀏覽器,行程沒了就該自己回來。
#     REMOTE_BROWSER_RESPAWN=0 可關閉(回到純手動)。
BROWSER_LAUNCHER = os.getenv("BROWSER_LAUNCHER", "/app/open-browser.sh")
RESPAWN_ENABLED = os.getenv("REMOTE_BROWSER_RESPAWN", "1") != "0"
RESPAWN_INTERVAL = int(os.getenv("REMOTE_BROWSER_RESPAWN_INTERVAL", "10"))
# session 剛建立的寬限(launcher 還在 exec chromium 的窗口)與重啟冷卻(避免秒崩秒重開的迴圈)。
RESPAWN_GRACE = 15
RESPAWN_COOLDOWN = 30
# 桌布(不黑)+ 面板捷徑指令。桌布用 hsetroot 上一個深色純色;面板用 tint2 讀 /app/tint2rc。
WALLPAPER_CMD = os.getenv("WALLPAPER_CMD", "hsetroot -solid #20232e")
PANEL_CMD = os.getenv("PANEL_CMD", "tint2 -c /app/tint2rc")

DEFAULT_HOMEPAGE = os.getenv("REMOTE_BROWSER_HOMEPAGE", "https://www.google.com")
DEFAULT_LANG = os.getenv("REMOTE_BROWSER_LANG", "zh-TW")
# 每 session 專屬臨時設定檔的父目錄(session 停止即刪,**不保留歷史**)。
PROFILE_TMP_BASE = os.getenv("REMOTE_BROWSER_PROFILE_TMP", "/tmp")
# KasmVNC web 層 Basic Auth 的密碼檔:固定路徑,不依賴 $HOME(Dockerfile 用 kasmvncpasswd 建於此)。
KASM_PASSWORD_FILE = os.getenv("KASM_PASSWORD_FILE", "/etc/kasmvnc/kasmpasswd")
# KasmVNC 內建 web server 要 serve 的 client 目錄(KasmVNC deb 內含 /usr/share/kasmvnc/www)。
HTTPD_DIR = os.getenv("HTTPD_DIR", "/usr/share/kasmvnc/www")


# 會進命令列的三個值的格式。geometry 進 Xkasmvnc 的參數(shlex.split),lang / homepage 進 BROWSER_CMD,
# 最後由 open-browser.sh 的 `sh -c` 執行——值本身再用 shlex.quote 包一次(見 create)。
# The shapes of the three values that reach a command line: geometry goes into Xkasmvnc's arguments, lang and
# homepage into BROWSER_CMD, which open-browser.sh runs with `sh -c`; create() also shell-quotes them.
GEOMETRY_RE = re.compile(r"^[1-9][0-9]{2,4}x[1-9][0-9]{2,4}$")
LANG_RE = re.compile(r"^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8}){0,3}$")
DEFAULT_GEOMETRY = "1280x720"
# 範例檔裡的值:照抄的部署等於用公開的 token。/ The example file's value: a deployment that copied it uses a public token.
EXAMPLE_TOKEN = "your-random-secret-string"


DEFAULT_VNC_USER = "telepy"
# 映像檔 build 時寫進密碼檔的預設值(公開的字串):沒有 token、也沒明確設密碼時才會留著用。
# The default written into the password file at build time (a public string); kept only without a token and without an explicit password.
DEFAULT_VNC_PASSWORD = "telepyvnc"


def derive_vnc_password(token):
    """從 INTERNAL_API_TOKEN 導出 KasmVNC 的密碼;後端用同一條式子(`remote_browser::derive_kasm_password`)。
    The KasmVNC password derived from INTERNAL_API_TOKEN; the backend uses the same formula."""
    return hashlib.sha256(("telepy-kasmvnc:" + token).encode()).hexdigest()[:32]


def vnc_password(explicit, token):
    """要寫進密碼檔的密碼:明確設了 KASM_WS_PASSWORD 就用它;否則有 token 就導出;兩個都沒有 = None(留著 build 時的檔)。
    The password to write: an explicit KASM_WS_PASSWORD, else the one derived from the token, else None (keep the build-time file)."""
    if explicit:
        return explicit
    if token:
        return derive_vnc_password(token)
    return None


def write_vnc_password(user, password, path):
    """用 kasmvncpasswd 把這組帳密寫進密碼檔(跟 Dockerfile 同一個指令);之後開的每個 session 都讀這個檔。
    Write the pair into the password file with kasmvncpasswd (the Dockerfile's command); every session started later reads it."""
    out = subprocess.run(["kasmvncpasswd", "-u", user, "-w", path], input=f"{password}\n{password}\n", text=True, capture_output=True, timeout=20)
    if out.returncode != 0:
        raise RuntimeError(f"kasmvncpasswd failed: {out.stderr.strip() or out.stdout.strip()}")


# 剪貼簿方向 → Xkasmvnc 的參數。SendCutText = 遠端 → 使用者,AcceptCutText = 使用者 → 遠端。在伺服器端關,
# 所以前端怎麼設都繞不過。不認得的值當成 off;沒給(舊的後端)= both,跟以前一樣。
# Clipboard direction → Xkasmvnc parameters. SendCutText = remote → person, AcceptCutText = person → remote. Switched
# off on the server, so nothing the web client does gets around it. An unknown value counts as off; none (an older
# backend) = both, as before.
CLIPBOARD_FLAGS = {
    "both": "",
    "to_remote": "-SendCutText 0",
    "off": "-SendCutText 0 -AcceptCutText 0",
}


def clipboard_flags(clipboard):
    if clipboard is None:
        return CLIPBOARD_FLAGS["both"]
    return CLIPBOARD_FLAGS.get(clipboard, CLIPBOARD_FLAGS["off"])


def _safe_geometry(geometry):
    """`寬x高`;不是就用預設(舊的設定值可能不合格式,不讓 session 因此開不起來)。/ WIDTHxHEIGHT, else the default."""
    g = (geometry or "").strip()
    if GEOMETRY_RE.match(g):
        return g
    logger.warning("ignoring geometry %r (not WIDTHxHEIGHT); using %s", geometry, DEFAULT_GEOMETRY)
    return DEFAULT_GEOMETRY


def _safe_lang(lang, fallback):
    """語言標籤(zh-TW、en-US…);不是就用 fallback。/ A language tag, else the fallback."""
    l = (lang or "").strip()
    if LANG_RE.match(l):
        return l
    if l:
        logger.warning("ignoring language %r (not a language tag); using %s", lang, fallback)
    return fallback


def _safe_homepage(homepage, fallback):
    """首頁:http(s) 網址或 about:blank,不含空白與控制字元;不是就用 fallback。/ An http(s) URL or about:blank."""
    h = (homepage or "").strip()
    ok = h == "about:blank" or (
        (h.startswith("http://") or h.startswith("https://"))
        and len(h) <= 2048
        and not any(c.isspace() or ord(c) < 0x20 or ord(c) == 0x7F for c in h))
    if ok:
        return h
    if h:
        logger.warning("ignoring homepage %r (not an http(s) URL); using %s", homepage, fallback)
    return fallback


def _accept_lang(lang: str) -> str:
    """
    chromium `--accept-lang` 的值:**乾淨的語言標籤清單,不帶 q-value**(例:zh-TW → 'zh-TW,zh,en')。

    關鍵(反爬蟲):chromium 用這個值同時決定 (a) HTTP Accept-Language header 與
    (b) navigator.languages。它會**自己**替 header 算 q-value —— 我們若先塞 q 進去,
    header 會疊成 'zh-TW,zh;q=0.9,zh;q=0.9;q=0.8,en;q=0.8;q=0.7'(雙重 q!),
    且 navigator.languages 變成 ['zh-TW','zh;q=0.9','en;q=0.8'](q 值洩漏)。兩者都是
    真瀏覽器絕不會有的機器人特徵。傳乾淨標籤 → header 得到正確的 'zh-TW,zh;q=0.9,en;q=0.8'、
    navigator.languages 得到乾淨的 ['zh-TW','zh','en']。(實測確認,見 docs/remote-browser.md)
    """
    base = (lang or "en-US").split("-")[0]
    tags = [lang, base]
    if base != "en":
        tags.append("en")
    seen, out = set(), []
    for t in tags:
        if t and t not in seen:
            seen.add(t)
            out.append(t)
    return ",".join(out)


def _resolve_vnc_bin():
    """
    找出可用的 VNC X server 二進位。KasmVNC 是 Xkasmvnc(本專案 KasmVNC 版採用)。
    優先序:VNC_SERVER_BIN(env)→ Xkasmvnc → 常見絕對路徑 →(相容)Xvnc/Xtigervnc。找不到就回
    預設,讓後續 spawn 丟出明確的 FileNotFoundError。
    """
    candidates = [os.getenv("VNC_SERVER_BIN"), "Xkasmvnc",
                  "/usr/bin/Xkasmvnc", "/usr/local/bin/Xkasmvnc",
                  "Xvnc", "Xtigervnc"]
    for cand in candidates:
        if cand and (shutil.which(cand) or os.path.exists(cand)):
            return cand
    return os.getenv("VNC_SERVER_BIN") or "Xkasmvnc"


class SessionManager:
    def __init__(self):
        self.vnc_bin = _resolve_vnc_bin()
        self.vnc_cmd = os.getenv("VNC_CMD", DEFAULT_VNC_CMD)
        self.wm_cmd = os.getenv("WM_CMD", DEFAULT_WM_CMD)
        self.browser_cmd = os.getenv("BROWSER_CMD", DEFAULT_BROWSER_CMD)
        self.display_base = int(os.getenv("DISPLAY_BASE", "10"))
        # KasmVNC 的 websocket 埠 auto = 8443 + display;ws_base 預設對齊,per-session 埠可預測。
        self.ws_base = int(os.getenv("WS_BASE", "8443"))
        self.ws_timeout = int(os.getenv("WS_TIMEOUT", os.getenv("RFB_TIMEOUT", "15")))
        # DevTools 埠 = cdp_base + display(只聽 127.0.0.1)。/ DevTools port per session (loopback only).
        self.cdp_base = int(os.getenv("CDP_BASE", "9300"))
        self.homepage = DEFAULT_HOMEPAGE
        self.lang = DEFAULT_LANG
        self.kasm_password_file = KASM_PASSWORD_FILE
        self.httpd_dir = HTTPD_DIR
        self._sessions = {}          # sid -> {display, ws_port, procs, proxy, profile_dir}
        self._used_displays = set()
        self._lock = threading.Lock()

    # --- allocation -------------------------------------------------------
    def _alloc_display(self):
        n = self.display_base
        while n in self._used_displays:
            n += 1
        self._used_displays.add(n)
        return n

    def count(self):
        with self._lock:
            return len(self._sessions)

    def _make_profile_dir(self):
        """
        建每 session 專屬的臨時設定檔目錄,回 (flag_str, profile_dir)。
        - 不保留歷史:session 停止時整個目錄刪除(見 stop)。
        - 完全並發隔離:Chromium 對同一 user-data-dir 有 SingletonLock;共用目錄(或不指定 →
          ~/.config/chromium)會讓第二個並發 session 的 chromium 委派給第一個後直接退出。
        """
        try:
            profile_dir = tempfile.mkdtemp(prefix="telepy-profile-", dir=PROFILE_TMP_BASE)
        except OSError:
            logger.warning("could not create ephemeral profile dir; chromium will use its default")
            return "", None
        return f"--user-data-dir={shlex.quote(profile_dir)}", profile_dir

    def _launcher_env_path(self, display):
        return f"/tmp/telepy-browser-{display}.env"

    def _write_launcher_env(self, display, browser_cmd, profile_dir):
        """
        把 BROWSER_CMD/HOME 落到 per-display env 檔。桌面端的啟動路徑(tint2 面板捷徑、
        openbox 根選單)不保證帶著 session_manager 的 extra_env —— 實測使用者點面板捷徑
        出現過「open-browser: BROWSER_CMD not set」而完全開不了瀏覽器。open-browser.sh 在
        環境遺失時會以 $DISPLAY source 這個檔案(session 停止即刪)。
        """
        path = self._launcher_env_path(display)
        try:
            with open(path, "w") as fh:
                fh.write(f"export BROWSER_CMD={shlex.quote(browser_cmd)}\n")
                if profile_dir:
                    fh.write(f"export HOME={shlex.quote(profile_dir)}\n")
        except OSError:
            logger.warning("could not write launcher env file %s (non-fatal)", path)
            return None
        return path

    def _rm_launcher_env(self, display):
        try:
            os.unlink(self._launcher_env_path(display))
        except OSError:
            pass

    # --- lifecycle --------------------------------------------------------
    def create(self, proxy, geometry="1280x720", lang=None, homepage=None, clipboard=None):
        if not proxy:
            raise ValueError("proxy required")
        with self._lock:
            display = self._alloc_display()
        ws_port = self.ws_base + display
        cdp_port = self.cdp_base + display
        disp = f":{display}"
        # 未指定或格式不對 → 退回 env 預設(REMOTE_BROWSER_LANG / REMOTE_BROWSER_HOMEPAGE);env 的值也不合格式就用內建的。
        # Unset or malformed → the env default; a malformed env default falls back to the built-in one.
        geometry = _safe_geometry(geometry)
        lang = _safe_lang(lang, _safe_lang(self.lang, "en-US"))
        homepage = _safe_homepage(homepage, _safe_homepage(self.homepage, "about:blank"))
        profile_flag, profile_dir = self._make_profile_dir()
        vnc_log = f"/tmp/telepy-vnc-{display}.log"
        procs = []
        try:
            vnc_cmd = self.vnc_cmd.format(
                vnc_bin=self.vnc_bin, display=display, geometry=geometry, ws_port=ws_port,
                kasm_password_file=self.kasm_password_file, httpd_dir=self.httpd_dir)
            # 接在後面,不是樣板裡的佔位符:自訂的 VNC_CMD 也一樣受限。/ Appended, not a placeholder: a custom VNC_CMD is limited too.
            vnc_cmd = (vnc_cmd + " " + clipboard_flags(clipboard)).strip()
            logger.info("spawn vnc: %s", vnc_cmd)   # 便於診斷實際旗標
            procs.append(self._spawn(vnc_cmd, log_path=vnc_log))
            if not self._wait_for_ws_port(ws_port, timeout=self.ws_timeout):
                # 把 VNC server 自己的錯誤訊息帶出來,讓「websocket 沒起來」可診斷(而非啞掉)。
                raise RuntimeError(
                    f"KasmVNC ({self.vnc_bin}) websocket port {ws_port} did not come up. "
                    f"Last log lines:\n{self._tail(vnc_log)}")
            # 每個值各包一次 shell 引號:這條指令最後是 `sh -c "$BROWSER_CMD"`(open-browser.sh),首頁網址裡的
            # `&`、`;`、`$( )` 不包起來就是 shell 語法。安全的字串 shlex.quote 不會動它。
            # Each value is shell-quoted: the command ends up in `sh -c "$BROWSER_CMD"`, where an unquoted `&`, `;`
            # or `$( )` in the homepage is shell syntax. shlex.quote leaves a plain string as it is.
            browser_cmd = self.browser_cmd.format(
                proxy=shlex.quote(proxy), homepage=shlex.quote(homepage), lang=shlex.quote(lang),
                accept_lang=shlex.quote(_accept_lang(lang)), profile_flag=profile_flag,
                cdp_flag=f"--remote-debugging-port={cdp_port} --remote-debugging-address=127.0.0.1")
            # 桌布(不黑)—— 一次性;失敗不致命。
            if WALLPAPER_CMD:
                try:
                    self._spawn(WALLPAPER_CMD, display=disp)
                except Exception:
                    logger.warning("wallpaper cmd failed (non-fatal)", exc_info=True)
            # BROWSER_CMD/HOME 傳給面板與啟動器:面板捷徑會以子行程繼承這組環境去開瀏覽器。
            # HOME 指到 session 專屬 profile 目錄:下載/dotfile 等家目錄寫入都進 session 目錄、停止即刪。
            browser_env = {"BROWSER_CMD": browser_cmd,
                           "HOME": profile_dir or os.environ.get("HOME", "/root")}
            # 桌面啟動路徑(tint2 捷徑/openbox 選單)的環境退路 —— 見 _write_launcher_env docstring。
            self._write_launcher_env(display, browser_cmd, profile_dir)
            # WM 也帶 browser_env:openbox 根選單(自訂 menu.xml)的「開啟瀏覽器」是 openbox 的
            # 子行程,環境不帶 BROWSER_CMD 時只能靠 env 檔退路 —— 直接給它,少一層依賴。
            # (實測血淚:舊版 openbox 沒帶 env,使用者從桌面選單開瀏覽器 → BROWSER_CMD not set。)
            if self.wm_cmd:
                procs.append(self._spawn(self.wm_cmd, display=disp, extra_env=browser_env))
            # 桌面面板(tint2):常駐,提供「開啟瀏覽器」捷徑(關窗後不黑、可自己再開)。
            if PANEL_CMD:
                procs.append(self._spawn(PANEL_CMD, display=disp, extra_env=browser_env))
            # 首次啟動:開一次瀏覽器(不自動重啟;之後由使用者點面板捷徑再開)。
            procs.append(self._spawn(
                ["sh", BROWSER_LAUNCHER],
                display=disp, lang=lang, extra_env=browser_env))
        except Exception:
            for p in procs:
                self._term(p)
            with self._lock:
                self._used_displays.discard(display)
            self._rm_profile_dir(profile_dir)
            self._rm_launcher_env(display)
            raise
        sid = uuid.uuid4().hex
        with self._lock:
            self._sessions[sid] = {"display": display, "ws_port": ws_port, "cdp_port": cdp_port,
                                   "procs": procs, "proxy": proxy,
                                   "profile_dir": profile_dir,
                                   # watchdog 重開 chromium 用 / for the chromium watchdog
                                   "browser_cmd": browser_cmd, "lang": lang,
                                   "created_at": time.time(), "last_respawn": 0.0}
        logger.info("session %s up: display %s ws %s profile %s (ephemeral)",
                    sid, disp, ws_port, profile_dir or "(chromium default)")
        return {"session_id": sid, "ws_port": ws_port}

    def cdp(self, session_id, action):
        """在該 session 的 chromium 上跑一個 agent 動作(見 cdp.py);沒有這個 session → KeyError。
        Run one agent action on the session's chromium (see cdp.py); KeyError for an unknown session."""
        with self._lock:
            sess = self._sessions.get(session_id)
        if not sess or not sess.get("cdp_port"):
            raise KeyError(session_id)
        return cdp.perform(sess["cdp_port"], action)

    def stop(self, session_id):
        with self._lock:
            sess = self._sessions.pop(session_id, None)
            if sess:
                self._used_displays.discard(sess["display"])
        if not sess:
            return False
        for p in sess["procs"]:
            self._term(p)
        self._rm_profile_dir(sess.get("profile_dir"))   # 不保留歷史:設定檔隨 session 刪除
        self._rm_launcher_env(sess["display"])
        logger.info("session %s stopped", session_id)
        return True

    def _rm_profile_dir(self, profile_dir):
        if not profile_dir:
            return
        try:
            shutil.rmtree(profile_dir, ignore_errors=True)
        except Exception:
            pass

    def stop_all(self):
        for sid in list(self._sessions.keys()):
            self.stop(sid)

    # --- chromium watchdog --------------------------------------------------
    def _chromium_alive(self, profile_dir):
        """以 --user-data-dir=<profile> 掃 /proc cmdline:此 session 是否還有 chromium 行程。
        (launcher 的 `sh -c "chromium …"` 也含這個字串,啟動過渡期同樣視為活著。)"""
        needle = f"--user-data-dir={profile_dir}".encode()
        for pid in os.listdir("/proc"):
            if not pid.isdigit():
                continue
            try:
                with open(f"/proc/{pid}/cmdline", "rb") as fh:
                    if needle in fh.read():
                        return True
            except OSError:
                continue
        return False

    def _watchdog_tick(self, now=None):
        """chromium 行程完全消失的 session → 用 open-browser.sh 重開(冪等:有視窗只會聚焦)。
        寬限期避開剛建立的 session;冷卻避免秒崩秒重開的迴圈。"""
        now = now or time.time()
        with self._lock:
            snapshot = [(sid, dict(sess)) for sid, sess in self._sessions.items()]
        for sid, sess in snapshot:
            profile_dir, browser_cmd = sess.get("profile_dir"), sess.get("browser_cmd")
            if not profile_dir or not browser_cmd:
                continue
            if (now - sess.get("created_at", 0)) < RESPAWN_GRACE:
                continue
            if (now - sess.get("last_respawn", 0)) < RESPAWN_COOLDOWN:
                continue
            if self._chromium_alive(profile_dir):
                continue
            logger.info("watchdog: chromium gone in session %s — respawning", sid)
            try:
                proc = self._spawn(["sh", BROWSER_LAUNCHER],
                                   display=f":{sess['display']}", lang=sess.get("lang"),
                                   extra_env={"BROWSER_CMD": browser_cmd, "HOME": profile_dir})
            except Exception:
                logger.warning("watchdog respawn failed for %s", sid, exc_info=True)
                continue
            with self._lock:
                live = self._sessions.get(sid)
                if live is not None:
                    live["procs"].append(proc)
                    live["last_respawn"] = now
                else:
                    # session 剛好在重開瞬間被停掉 → 把剛起的行程收掉。
                    self._term(proc)

    def start_watchdog(self):
        def _loop():
            while True:
                time.sleep(RESPAWN_INTERVAL)
                try:
                    self._watchdog_tick()
                except Exception:
                    logger.warning("watchdog tick errored", exc_info=True)
        threading.Thread(target=_loop, daemon=True).start()

    # --- process helpers (mocked in tests) --------------------------------
    def _spawn(self, cmd, display=None, log_path=None, lang=None, extra_env=None):
        env = dict(os.environ)
        if display:
            env["DISPLAY"] = display
        if extra_env:
            env.update({k: v for k, v in extra_env.items() if v})
        if lang:
            # 反爬蟲:讓 chromium 的 navigator.language(s) 與行程 locale 一致、非空。
            base = lang.replace("-", "_")
            env.setdefault("LANG", f"{base}.UTF-8")
            env.setdefault("LANGUAGE", f"{lang}:{lang.split('-')[0]}")
            env.setdefault("LC_ALL", f"{base}.UTF-8")
        out = None
        if log_path:
            try:
                out = open(log_path, "wb")
            except OSError:
                out = None
        argv = cmd if isinstance(cmd, list) else shlex.split(cmd)
        return subprocess.Popen(argv, env=env, start_new_session=True,
                                stdout=out, stderr=subprocess.STDOUT)

    def _tail(self, path, n=25):
        try:
            with open(path, "r", errors="replace") as f:
                return "".join(f.readlines()[-n:]).strip() or "(empty)"
        except OSError:
            return "(no log)"

    def _wait_for_ws_port(self, port, timeout=15):
        """等 KasmVNC 的 websocket 埠 TCP 層 listen(能連上即視為就緒)。"""
        deadline = time.time() + timeout
        while time.time() < deadline:
            with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
                s.settimeout(0.5)
                try:
                    s.connect(("127.0.0.1", port))
                    return True
                except OSError:
                    time.sleep(0.2)
        return False

    def _term(self, p):
        # 整個 process group 一起收(chromium 會 fork 一堆子行程)。
        # start_new_session=True → 子行程的 pgid == 它自己的 pid,直接對 p.pid killpg:
        # 就算 group leader(例如 respawn 迴圈的 sh)已先死,只要 group 內還有成員
        # (孤兒 chromium),killpg 依然殺得到 —— 不能用 getpgid(leader 死了會丟例外而漏殺)。
        try:
            os.killpg(p.pid, signal.SIGTERM)
        except ProcessLookupError:
            return   # 整個 group 都不在了
        except Exception:
            try:
                p.terminate()
            except Exception:
                pass
        try:
            p.wait(timeout=5)
        except Exception:
            pass
        try:
            os.killpg(p.pid, signal.SIGKILL)   # 保險:TERM 後還活著的成員一律 KILL
        except Exception:
            try:
                p.kill()
            except Exception:
                pass


class _Handler(BaseHTTPRequestHandler):
    manager = None
    token = ""

    def _auth_ok(self):
        # 固定時間比對。/ A constant-time comparison.
        return hmac.compare_digest(self.headers.get("X-Internal-Token", "").encode(), self.token.encode())

    def _send(self, code, obj):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/healthz":
            return self._send(200, {"status": "ok", "active": self.manager.count()})
        self._send(404, {"error": "not found"})

    def do_POST(self):
        if not self._auth_ok():
            return self._send(403, {"error": "forbidden"})
        parts = self.path.strip("/").split("/")
        if len(parts) == 3 and parts[0] == "sessions" and parts[2] == "cdp":
            return self._cdp(parts[1])
        if self.path != "/sessions":
            return self._send(404, {"error": "not found"})
        length = int(self.headers.get("Content-Length", 0) or 0)
        try:
            data = json.loads(self.rfile.read(length) or b"{}")
        except ValueError:
            return self._send(400, {"error": "bad json"})
        proxy = data.get("proxy")
        if not proxy:
            return self._send(400, {"error": "proxy required"})
        try:
            out = self.manager.create(
                proxy,
                data.get("geometry", "1280x720"),
                lang=data.get("lang"),
                homepage=data.get("homepage"),
                clipboard=data.get("clipboard"),
            )
        except Exception as e:
            logger.exception("create failed")
            return self._send(500, {"error": str(e)})
        self._send(201, out)

    def _cdp(self, sid):
        """POST /sessions/<id>/cdp:MCP agent 的瀏覽器動作(導向、截圖、讀頁面、點、打字)。/ An agent's browser action."""
        length = int(self.headers.get("Content-Length", 0) or 0)
        try:
            action = json.loads(self.rfile.read(length) or b"{}")
        except ValueError:
            return self._send(400, {"error": "bad json"})
        if not isinstance(action, dict):
            return self._send(400, {"error": "bad json"})
        try:
            out = self.manager.cdp(sid, action)
        except KeyError:
            return self._send(404, {"error": "unknown session"})
        except cdp.CdpError as e:
            return self._send(422, {"error": str(e)})
        except Exception as e:  # noqa: BLE001 — 動作失敗不能拖垮 session-manager / never take the manager down
            logger.exception("cdp action failed")
            return self._send(500, {"error": str(e)})
        self._send(200, out)

    def do_DELETE(self):
        if not self._auth_ok():
            return self._send(403, {"error": "forbidden"})
        if self.path.startswith("/sessions/"):
            sid = self.path.split("/", 2)[2]
            ok = self.manager.stop(sid)
            return self._send(200 if ok else 404,
                              {"status": "stopped" if ok else "unknown"})
        self._send(404, {"error": "not found"})

    def log_message(self, *args):
        pass  # 靜音預設 access log(用自己的 logger)


def main():
    mgr = SessionManager()
    if RESPAWN_ENABLED:
        mgr.start_watchdog()
    _Handler.manager = mgr
    _Handler.token = os.getenv("INTERNAL_API_TOKEN", "")
    if not _Handler.token:
        logger.warning("INTERNAL_API_TOKEN is empty: anything that can reach this port can start and drive browser sessions. "
                       "Set a long random value in .env and recreate the backend and kasm-browser containers.")
    elif _Handler.token == EXAMPLE_TOKEN:
        logger.warning("INTERNAL_API_TOKEN is still the example value from .env.example, which is public. "
                       "Set a long random value in .env and recreate the backend and kasm-browser containers.")
    # 每個 session 的 KasmVNC 聽在容器的所有介面上,擋住別的容器的只有這組 Basic Auth:沒明確設密碼時從 token 導出,
    # 不留 build 時那個公開的預設值。寫不進去就不啟動——後端送的是新的密碼,留著舊檔只會每個 session 都 401。
    # Each session's KasmVNC listens on every interface of the container; this basic-auth pair is all that keeps other
    # containers out. Without an explicit password it is derived from the token instead of staying the public build-time
    # default. Failing to write it stops the start: the backend sends the new one, so the old file would 401 every session.
    password = vnc_password(os.getenv("KASM_WS_PASSWORD", ""), _Handler.token)
    if password is not None:
        write_vnc_password(os.getenv("KASM_WS_USER", "") or DEFAULT_VNC_USER, password, KASM_PASSWORD_FILE)
        logger.info("KasmVNC password set (%s)", "from KASM_WS_PASSWORD" if os.getenv("KASM_WS_PASSWORD", "") else "derived from INTERNAL_API_TOKEN")
    else:
        logger.warning("KasmVNC keeps its build-time default password: set INTERNAL_API_TOKEN (or KASM_WS_PASSWORD).")
    port = int(os.getenv("SESSION_MANAGER_PORT", "7000"))

    def _graceful(*_a):
        logger.info("shutting down; stopping all sessions")
        mgr.stop_all()
        sys.exit(0)
    signal.signal(signal.SIGTERM, _graceful)
    signal.signal(signal.SIGINT, _graceful)

    logger.info("listening on :%d", port)
    ThreadingHTTPServer(("0.0.0.0", port), _Handler).serve_forever()


if __name__ == "__main__":
    main()
