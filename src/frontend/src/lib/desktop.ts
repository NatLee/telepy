/**
 * 網頁內遠端桌面的純函式（無 React）：型別、預設埠、從掃描結果猜桌面、錯誤碼 → 翻譯 key + 「卡在哪一段」。
 * 「卡在哪一段」驅動 info 視覺說明（DesktopFlow）把哪條線 / 哪個節點標成失敗。
 * Pure helpers for the in-browser remote desktop: types, default ports, desktop detection from scan results, and
 * error codes → a translation key plus the hop where it stopped (drives the DesktopFlow diagram).
 */
import type { TranslationKey } from "@/locales/en";
import type { SpotState } from "@/lib/flow";

export type { SpotState };

export type DesktopProtocol = "rdp" | "vnc";
/**
 * 桌面頁的模式：guacd 畫在瀏覽器裡的 RDP / VNC，或 Telepy 只負責轉發、用原生 client 看的 RustDesk（Direct IP）。
 * The page's mode: RDP / VNC rendered by guacd, or RustDesk, which Telepy forwards for the native client.
 */
export type DesktopMode = DesktopProtocol | "rustdesk";
/**
 * 剪貼簿方向：both = 雙向、to_remote = 只能貼進遠端、off = 關閉。每個人自己選（個人設定 `desktop_clipboard`），
 * 站台的同名設定是上限，實際用的是較窄的那個（和後端 `Clipboard::within` 一樣）。
 * Clipboard direction. Each user picks one; the site setting of the same name is the ceiling and the narrower applies
 * (mirrors the backend's `Clipboard::within`).
 */
export type ClipboardPolicy = "both" | "to_remote" | "off";
export const CLIPBOARD_VALUES: readonly ClipboardPolicy[] = ["both", "to_remote", "off"];
const CLIPBOARD_RANK: Record<ClipboardPolicy, number> = { off: 0, to_remote: 1, both: 2 };
export const CLIPBOARD_LABEL: Record<ClipboardPolicy, TranslationKey> = { both: "desktop.clipboard.both", to_remote: "desktop.clipboard.toRemote", off: "desktop.clipboard.off" };

export function isClipboardPolicy(value: unknown): value is ClipboardPolicy {
    return typeof value === "string" && (CLIPBOARD_VALUES as readonly string[]).includes(value);
}

/** 這個方向在上限之內嗎（超過的選項要關掉）。/ Whether a direction fits under the limit. */
export function clipboardAllowed(value: ClipboardPolicy, limit: ClipboardPolicy): boolean {
    return CLIPBOARD_RANK[value] <= CLIPBOARD_RANK[limit];
}

/** 使用者的選擇套上上限。/ The user's choice capped by the site limit. */
export function clipboardWithin(choice: ClipboardPolicy, limit: ClipboardPolicy): ClipboardPolicy {
    return clipboardAllowed(choice, limit) ? choice : limit;
}
/** RustDesk 的 Direct IP Access 埠。/ RustDesk's Direct IP Access port. */
export const RUSTDESK_PORT = 21118;
/** 畫質預設（start 時送給後端 → guacd 參數）。/ Quality preset, turned into guacd parameters at start. */
export type DesktopQuality = "auto" | "speed" | "sharp";
export const QUALITY_VALUES: readonly DesktopQuality[] = ["auto", "speed", "sharp"];
export const QUALITY_LABEL: Record<DesktopQuality, TranslationKey> = { auto: "desktop.quality.auto", speed: "desktop.quality.speed", sharp: "desktop.quality.sharp" };
export const QUALITY_HINT: Record<DesktopQuality, TranslationKey> = {
    auto: "desktop.quality.hint.auto",
    speed: "desktop.quality.hint.speed",
    sharp: "desktop.quality.hint.sharp",
};
/** Ctrl 當 ⌘：auto = 偵測到 macOS 桌面且瀏覽器不是 Mac 時開。/ auto = on for macOS desktops from a non-Mac browser. */
export type CtrlAsCmdMode = "auto" | "on" | "off";
export const CTRL_MODE_VALUES: readonly CtrlAsCmdMode[] = ["auto", "on", "off"];

export const DEFAULT_PORT: Record<DesktopMode, number> = { rdp: 3389, vnc: 5900, rustdesk: RUSTDESK_PORT };

/** `GET …/desktop/probe` 的回應。/ The probe response. */
export interface DesktopProbe {
    reachable: boolean;
    target: { host: string; port: number; label: string; lan_host_id: number | null };
    username: string;
}

/** `POST /api/reverse/server/{id}/desktop/start` 的回應。/ The start response. */
export interface DesktopStart {
    session_id: string;
    ws_path: string;
    ticket: string;
    expires_in: number;
    protocol: DesktopProtocol;
    /** 實際用的方向（選擇套上上限）。/ The direction in effect (the choice under the limit). */
    clipboard: ClipboardPolicy;
    /** 站台上限。/ The site's ceiling. */
    clipboard_limit: ClipboardPolicy;
    quality: DesktopQuality;
    /** 這次有聲音（只有 RDP）。/ Sound is on for this session (RDP only). */
    audio?: boolean;
    /** 遠端解析度跟著框走（瀏覽器送 `size`）。/ The remote resolution follows the frame. */
    resize?: boolean;
    /** 站台的解析度上限（長邊）。/ The site's resolution ceiling (longer side). */
    max_resolution?: number;
    target: { host: string; port: number; label: string; lan_host_id: number | null };
    username: string;
    /** RDP 預檢看到的：伺服器選的安全層，或它回的協商失敗。/ What the RDP pre-flight saw: the server's security layer or its refusal. */
    rdp?: RdpPreflight | null;
}

/** RDP 預檢的結果（後端 `desktop/rdp_probe.rs`）。/ The RDP pre-flight's result (`desktop/rdp_probe.rs`). */
export interface RdpPreflight {
    /** rdp | tls | nla | nla_ex | rdstls | other */
    security: string;
    /** RDP_NEG_FAILURE，例如 ssl_not_allowed_by_server。/ The negotiation failure, e.g. ssl_not_allowed_by_server. */
    failure: string | null;
}

/** 安全層給人看的名字（技術名詞不翻）。/ The security layer's name for people (technical names stay untranslated). */
export function rdpSecurityLabel(security: string): string {
    switch (security) {
        case "nla":
        case "nla_ex":
            return "NLA";
        case "tls":
            return "TLS";
        case "rdstls":
            return "RDSTLS";
        case "rdp":
            return "RDP";
        default:
            return security;
    }
}

/**
 * 裝置是 Windows 裡的 WSL 嗎（裝置資訊的核心版本；跟後端 `rdp_probe::is_wsl` 同一條規則）。
 * Is the device WSL inside Windows (by the kernel in its facts; the same rule as the backend's `rdp_probe::is_wsl`)?
 */
export function isWslKernel(kernel: string | null | undefined): boolean {
    const k = (kernel ?? "").toLowerCase();
    return k.includes("microsoft-standard-wsl") || k.endsWith("-microsoft") || k.includes("-microsoft ");
}

/** 聲音偏好（帳號上的遠端桌面偏好 `audio`，預設關：吃頻寬）。/ The sound preference (on the account; off by default: it costs bandwidth). */
export type AudioPref = "on" | "off";

/** 這種連法有沒有聲音可開：RDP、RustDesk 有；guacd 的 VNC 沒有。/ Whether this mode can carry sound (not guacd's VNC). */
export function soundAvailable(mode: DesktopMode): boolean {
    return mode !== "vnc";
}

/** Ctrl 是否送成 ⌘。/ Whether Control goes out as Command. */
export function ctrlAsCmd(mode: CtrlAsCmdMode, remoteOs: string | null, browserIsMac: boolean): boolean {
    if (mode === "on") return true;
    if (mode === "off") return false;
    return remoteOs === "darwin" && !browserIsMac;
}

export function isMacBrowser(nav: { platform?: string; userAgent?: string } | undefined): boolean {
    if (!nav) return false;
    return /Mac|iPhone|iPad|iPod/.test(nav.platform || "") || /Macintosh|Mac OS X/.test(nav.userAgent || "");
}

/** 連線的階段（驅動按鈕與示意圖）。/ Connection phase (drives the buttons and the diagram). */
export type DesktopPhase = "idle" | "starting" | "connecting" | "connected" | "failed";

/**
 * 路徑上的位置：你的瀏覽器 ─web─ Telepy ─tunnel─ 裝置 ─reach─ 桌面。
 * Positions on the path: browser ─web─ Telepy ─tunnel─ device ─reach─ desktop.
 */
export type FlowSpot = "browser" | "web" | "telepy" | "tunnel" | "device" | "reach" | "target";

export interface DesktopFailure {
    key: TranslationKey;
    vars?: Record<string, string | number>;
    at: FlowSpot;
    /** 第二句：可以怎麼做（例如 WSL 的情況）。/ A second sentence: what to do (e.g. for WSL). */
    hint?: { key: TranslationKey; vars?: Record<string, string | number> };
    /** 斷的是瀏覽器到 Telepy 這一段，桌面沒事：可以自己接回（lib/desktopResume.ts）。/ It was the browser's connection to Telepy, the desktop is fine: it can be taken up again (lib/desktopResume.ts). */
    lost?: boolean;
}

/** 畫面出來過之後，瀏覽器和 Telepy 之間的連線斷了。/ The browser lost its connection to Telepy after the picture had shown. */
export const LOST: DesktopFailure = { key: "desktop.err.lost", at: "web", lost: true };

/** 這台主機掃描到的桌面服務（3389 = RDP、5900–5909 = VNC、21118 = RustDesk）。/ Desktop services seen on a host. */
export function desktopPorts(openPorts: number[]): { protocol: DesktopMode; port: number }[] {
    const out: { protocol: DesktopMode; port: number }[] = [];
    for (const p of [...openPorts].sort((a, b) => a - b)) {
        if (p === 3389) out.push({ protocol: "rdp", port: p });
        else if (p >= 5900 && p <= 5909) out.push({ protocol: "vnc", port: p });
        else if (p === RUSTDESK_PORT) out.push({ protocol: "rustdesk", port: p });
    }
    return out;
}

export function isValidPort(value: string): boolean {
    if (!/^\d{1,5}$/.test(value.trim())) return false;
    const n = Number(value);
    return n >= 1 && n <= 65535;
}

/** start API 失敗（`{error, code}` + HTTP 狀態）。/ A failed start call. */
/**
 * 開始 / 探測失敗的說明。RustDesk 的埠被拒（`target_unreachable`）幾乎都是那台 RustDesk 沒開 Direct IP Access，
 * 所以 RustDesk 模式給它自己的說明，不是 RDP / VNC 那句。
 * Why a start or probe failed. A refused RustDesk port almost always means Direct IP Access is off on that RustDesk,
 * so RustDesk mode gets its own explanation instead of the RDP / VNC one.
 */
/** 預檢時對面回的不是 RDP：那是什麼（後端的 `seen`）。/ What answered instead of RDP (the backend's `seen`). */
const SEEN_KEY: Record<string, TranslationKey> = {
    ssh: "desktop.err.seen.ssh",
    http: "desktop.err.seen.http",
    text: "desktop.err.seen.other",
    binary: "desktop.err.seen.other",
};

/**
 * `extra`：RDP 預檢的錯誤附的東西——`seen`（回答的是什麼）與 `wsl`（目標是 WSL 裝置本身）。
 * `extra`: what an RDP pre-flight error carries — `seen` (what answered) and `wsl` (the target is a WSL device itself).
 */
export function startFailure(code: string | undefined, status: number, vars: { account: string; address: string }, mode: DesktopMode = "rdp", extra: { seen?: string | null; wsl?: boolean | null } = {}): DesktopFailure {
    const wslHint = extra.wsl ? { hint: { key: "desktop.err.wslHint" as TranslationKey } } : {};
    switch (code) {
        case "rdp_no_answer":
            return { key: "desktop.err.rdpNoAnswer", vars: { address: vars.address }, at: "target", ...wslHint };
        case "rdp_silent":
            return { key: "desktop.err.rdpSilent", vars: { address: vars.address }, at: "target", ...wslHint };
        case "rdp_not_rdp":
            return { key: SEEN_KEY[extra.seen ?? ""] ?? "desktop.err.seen.other", vars: { address: vars.address }, at: "target", ...wslHint };
        case "device_offline":
            return { key: "desktop.err.deviceOffline", at: "tunnel" };
        case "device_auth":
            return { key: "desktop.err.deviceAuth", vars: { account: vars.account }, at: "device" };
        case "host_key_changed":
            return { key: "desktop.err.hostKeyChanged", at: "device" };
        case "device_claimed":
            return { key: "desktop.err.deviceClaimed", at: "device" };
        case "forwarding_disabled":
            return { key: "desktop.err.forwardingDisabled", at: "device" };
        case "target_unreachable":
            return mode === "rustdesk"
                ? { key: "desktop.err.rdDirectIpOff", vars: { address: vars.address }, at: "reach" }
                : { key: "desktop.err.targetUnreachable", vars: { address: vars.address }, at: "reach" };
        case "device_unreachable":
            return { key: "desktop.err.deviceUnreachable", at: "device" };
        case "desktop_busy":
            return { key: "desktop.err.busy", at: "telepy" };
        case "desktop_disabled":
            return { key: "desktop.err.disabled", at: "telepy" };
    }
    if (status === 403) return { key: "desktop.err.forbidden", at: "telepy" };
    if (status === 404) return { key: "desktop.err.notFound", at: "telepy" };
    return { key: "desktop.err.start", at: "telepy" };
}

/**
 * 連線中斷：後端的關閉碼（4xxx，放在 Guacamole status code）或 guacd 的 Guacamole 狀態碼。null = 正常結束。
 * The session ended: our 4xxx close codes (carried as the Guacamole status) or guacd's status codes. null = normal.
 */
/**
 * WebSocket 自己斷了（不是 guacd 說的）：我們的 4xxx 關閉碼照舊，其餘是 guacamole 從瀏覽器的關閉碼（1006、1001…）或
 * 「15 秒沒收到東西」翻出來的狀態碼——說的是瀏覽器到 Telepy 這一段，不是桌面。以前當成桌面沒有回應，手機一鎖定就怪到那台 Mac 頭上。
 * The WebSocket itself ended (guacd did not say so): our own 4xxx codes keep their meaning; the rest are what guacamole
 * made of the browser's close code (1006, 1001…) or of 15 s without data, and are about the browser's way to Telepy, not
 * about the desktop. They used to read "the desktop did not answer", which blamed the Mac when a phone locked itself.
 */
export function socketFailure(code: number, message?: string, shown = false): DesktopFailure | null {
    if (code === 0 || code === 1000 || code >= 4000) return sessionFailure(code, message);
    // 關閉原因讀不出代碼：伺服器特地說了話，不是斷線，不能自己接回。/ A reason without a code: the server said something on purpose, so this is no lost connection to take up again.
    if (Number.isNaN(code)) return { key: "desktop.err.stopped", at: "telepy" };
    return shown ? LOST : { key: "desktop.err.network", at: "web" };
}

export function sessionFailure(code: number, message?: string, rdp?: RdpPreflight | null, shown = false): DesktopFailure | null {
    // 畫面已經出來過（登入早就通過了），桌面那一端才斷：不是「登入被拒」。常見於桌面自己重啟了 VNC / RDP 服務，
    // 例如 Raspberry Pi 第一次登入時從登入畫面換成使用者的桌面。
    // The picture had shown (the sign-in passed long ago) and then the desktop's side dropped: not a rejected login.
    // Typical when the desktop restarts its own server, as a Raspberry Pi does when the first sign-in starts the desktop.
    if (shown && (code === 0x0203 || code === 0x0207 || code === 0x0208)) return { key: "desktop.err.dropped", at: "target" };
    switch (code) {
        case 0:
        case 1000:
            return null;
        case 4404:
            return { key: "desktop.err.expired", at: "web" };
        case 4403:
            return { key: "desktop.err.forbidden", at: "telepy" };
        case 4011:
            return { key: "desktop.err.engine", at: "telepy" };
        case 4013:
            return { key: "desktop.err.engineClosed", at: "telepy" };
        case 4014:
            return { key: "desktop.err.stopped", at: "telepy" };
        case 4024:
            return { key: "desktop.err.deviceChanged", at: "telepy" };
        case 4400:
            return { key: "desktop.err.protocol", at: "web" };
        case 4009:
            return { key: "desktop.err.stopped", at: "telepy" };
        case 4010:
            return { key: "desktop.err.signedOut", at: "web" };
        // VNC 的安全握手（後端替 guacd 做的那段）：要帳號而沒填 / 只有用不了的安全類型 / 帳密被拒。
        // The VNC security handshake Telepy runs for guacd: no username given / only unusable security types / login rejected.
        case 4020:
            return { key: "desktop.err.vncNeedsUser", at: "target" };
        case 4021:
            return { key: "desktop.err.vncSecurity", at: "target" };
        case 4022:
            return { key: "desktop.err.loginRejected", at: "target" };
        // Guacamole.Status.Code
        case 0x0201: // SERVER_BUSY
            return { key: "desktop.err.busy", at: "telepy" };
        case 0x0202: // UPSTREAM_TIMEOUT
            return { key: "desktop.err.timeout", at: "target" };
        case 0x0203: // UPSTREAM_ERROR（RDP 帳密錯誤、NLA 失敗常落在這）/ often a failed RDP login
        case 0x0301: // CLIENT_UNAUTHORIZED
        case 0x0303: // CLIENT_FORBIDDEN
            return { key: "desktop.err.loginRejected", at: "target" };
        case 0x0207: // UPSTREAM_NOT_FOUND
        case 0x0208: // UPSTREAM_UNAVAILABLE
            // 預檢時那裡回答得像 RDP 伺服器：斷在 guacd 自己的握手（安全層 / 帳號），不是「沒有回應」。
            // The pre-flight saw an RDP server: it broke in guacd's own handshake (security / login), not "no answer".
            if (rdp) {
                return rdp.failure
                    ? { key: "desktop.err.rdpRefusedSecurity", vars: { reason: rdp.failure }, at: "target" }
                    : { key: "desktop.err.rdpHandshake", vars: { security: rdpSecurityLabel(rdp.security) }, at: "target" };
            }
            return { key: "desktop.err.noAnswer", at: "target" };
        case 0x0209: // SESSION_CONFLICT
            return { key: "desktop.err.conflict", at: "target" };
        case 0x020a: // SESSION_TIMEOUT
            return { key: "desktop.err.remoteIdle", at: "target" };
        case 0x020b: // SESSION_CLOSED
            return { key: "desktop.err.remoteClosed", at: "target" };
        case 0x0308: // CLIENT_TIMEOUT
            return { key: "desktop.err.timeout", at: "web" };
    }
    return { key: "desktop.err.generic", vars: { message: message || String(code) }, at: "telepy" };
}

/** 經過了多久：`42s` / `3:05` / `1:02:09`。/ Elapsed time for the toolbar. */
export function formatElapsed(seconds: number): string {
    const s = Math.max(0, Math.floor(seconds));
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const sec = s % 60;
    if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}`;
    if (m > 0) return `${m}:${String(sec).padStart(2, "0")}`;
    return `${sec}s`;
}

/**
 * 示意圖每一段的狀態。/ The state of every spot on the diagram.
 * - idle：全部待命；starting：Telepy→裝置那段在做（開通道）；connecting：前兩段好了，裝置→桌面在登入；
 *   connected：全部通；failed：失敗那段之前都算通、那段標紅、之後待命。
 */
const ORDER: FlowSpot[] = ["browser", "web", "telepy", "tunnel", "device", "reach", "target"];

export function spotStates(phase: DesktopPhase, failure: DesktopFailure | null): Record<FlowSpot, SpotState> {
    const all = (s: SpotState) => Object.fromEntries(ORDER.map((k) => [k, s])) as Record<FlowSpot, SpotState>;
    if (phase === "idle") return all("waiting");
    if (phase === "connected") return all("ok");
    if (phase === "failed" && failure) {
        const at = ORDER.indexOf(failure.at);
        return Object.fromEntries(ORDER.map((k, i) => [k, i < at ? "ok" : i === at ? "failed" : "waiting"])) as Record<FlowSpot, SpotState>;
    }
    // starting：REST 正在檢查權限、經裝置開到桌面的通道（桌面本身還沒碰）。connecting：通道好了，guacd 正在登入桌面。
    // starting: the REST call checks access and opens the channel through the device. connecting: guacd is logging in.
    const from = ORDER.indexOf(phase === "starting" ? "telepy" : "target");
    const to = phase === "starting" ? ORDER.indexOf("reach") : ORDER.indexOf("target");
    return Object.fromEntries(ORDER.map((k, i) => [k, i < from ? "ok" : i <= to ? "active" : "waiting"])) as Record<FlowSpot, SpotState>;
}
