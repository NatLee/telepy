import React, { useState, useEffect, useLayoutEffect, useRef, useCallback, useMemo } from "react";
import { createPortal } from "react-dom";
import { Button } from "@/components/ui/button";
import { MonitorPlay, MonitorX, AlertCircle, Languages, Network, X, Keyboard, MousePointer2, Hand, Maximize2, Minimize2, Minus, Plus, Shrink, Scaling } from "lucide-react";
import { cn } from "@/lib/utils";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { ProgressSteps } from "@/components/flow/ProgressSteps";
import { BrowserStartPath } from "@/components/tunnels/BrowserStartPath";
import { DevicePorts } from "@/components/tunnels/DevicePorts";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Modal } from "@/components/ui/Modal";
import { useDevicePorts } from "@/hooks/useDevicePorts";
import { useVisualZoom } from "@/hooks/useVisualZoom";
import { useKeyboardSteady } from "@/hooks/useKeyboardSteady";
import { useFixedTouch, useTouchpad, type ZoomApi } from "@/hooks/useTouchpad";
import { useDesktopZoom } from "@/hooks/useDesktopZoom";
import { useKeyboardInset } from "@/hooks/useKeyboardInset";
import { CoverHost } from "@/components/desktop/CoverHost";
import { ZoomControl } from "@/components/desktop/ZoomControl";
import { useMediaQuery } from "@/hooks/useMediaQuery";
import { useStoredChoice } from "@/hooks/useStoredChoice";
import { TOUCH_MODE_KEY, type TouchMode } from "@/lib/touchpad";
import { isZoomed } from "@/lib/pageZoom";
import { ZoomOverlay } from "@/components/tunnels/ZoomOverlay";
import { afterStart, browserLine, browserSteps, BROWSER_STEPS, startTarget, type BrowserStepEvent } from "@/lib/browserStart";
import { applyCheck, portName } from "@/lib/devicePorts";
import { serviceName } from "@/lib/lanConnect";
import type { RunPhase } from "@/lib/progressSteps";
import { useNotificationHandlers } from "@/lib/websocket";
import { NOTIFICATION_ACTIONS, type NotificationPayload } from "@/types/notification";
import { getWsOrigin } from "@/lib/wsCommon";
import KasmUI from "@/vendor/kasm-novnc/app/ui.js";
import { useI18n } from "@/lib/i18n";
import type { TranslationKey } from "@/locales/en";
import { DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuLabel, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuTrigger } from "@/components/ui/dropdown-menu";
import { ConnectionBar, viewNoteKey } from "@/components/remote/ConnectionBar";
import { measureScreen, ResolutionChain } from "@/components/remote/ResolutionChain";
import { useImmersive } from "@/hooks/useImmersive";
import { clampScreenSize, FIXED_SIZE_KEY, FIXED_SIZES, fixedSizeOf, FOLLOW_KEY, maxResolutionOf, requestedScreenSize, type FixedSizeId, type ScreenSize } from "@/lib/browserView";
import type { ChainInput } from "@/lib/resolutionChain";

export type RemoteBrowserPhase = "idle" | "connecting" | "connected";

export interface RemoteBrowserPanelProps {
    serverId: string;
    username: string;
    onActiveChange?: (isActive: boolean) => void;
    /** 一開始要打開的網頁（區網主機的網頁，http / https）；沒給 = 站台設定的首頁。/ The page to open first; none = the site's homepage. */
    startUrl?: string | null;
    /** 掛上就開始（使用者已經按了「打開」）。有 `startUrl` 而這個是 false = 網址是外面帶來的：先顯示要開哪個網頁，
     *  按了才開始。/ Start as soon as it mounts (someone already asked to open a page). A `startUrl` without this means
     *  the address came from outside: the page to open is shown first and nothing starts until the button is pressed. */
    autoStart?: boolean;
    /** `n` 每變一次就在同一個瀏覽器開新分頁到 `url`（還在開就排隊，停了就用它重新開始）。
     *  Each new `n` opens `url` in a new tab of this browser (queued while starting; a stopped browser starts on it). */
    openRequest?: { url: string; n: number } | null;
    /** 狀態變了（dock 分頁的點）。/ Phase changes (the dock tab's dot). */
    onPhase?: (phase: RemoteBrowserPhase) => void;
    /** 不要自己的標題列（網路頁的 dock：分頁的 × 就是停止，IME 開關在 dock 的標題列）。
     *  No header of its own (the network page's dock: the tab's × stops it, the IME switch sits in the dock's bar). */
    bare?: boolean;
    /** 面板現在看不看得到（終端機頁把它藏在終端機後面時 = false）：看得到才去問裝置的 port。預設看得到。
     *  Whether the panel is on screen (false while the terminal page hides it behind the terminal): the device's ports
     *  are only asked for while it is. Default true. */
    visible?: boolean;
    /** 由外面控制的 IME 開關（`bare` 時用）。/ The IME switch, controlled from outside (with `bare`). */
    ime?: boolean;
}

/**
 * 切換 IME 並把焦點交回遠端畫面。noVNC 設定 IME 時自己會 focus；觸控裝置上焦點就是鍵盤，所以只有切換前就在打字時才留著，
 * 否則收回——鍵盤不會自己跳出來，要打字用標題列的鍵盤按鈕。
 * Switch the IME and give focus back to the remote screen. noVNC focuses by itself when the IME is set; on touch devices
 * focus means the keyboard, so it stays only if you were already typing, else it is taken back — the keyboard never
 * pops up on its own; the header's keyboard button is the way to type.
 */
function setIme(rfb: { keyboard: { enableIME: boolean }; focus(): void; blur(): void }, on: boolean) {
    const coarse = typeof window !== "undefined" && window.matchMedia("(pointer: coarse)").matches;
    const typing = document.activeElement?.tagName === "TEXTAREA";
    rfb.keyboard.enableIME = on;
    try {
        if (!coarse) rfb.focus();
        else if (typing) rfb.focus();
        else rfb.blur();
    } catch { /* noop */ }
}

const ZOOM_BTN = "grid size-8 place-items-center rounded-md text-foreground hover:bg-muted disabled:text-muted-foreground/50 disabled:hover:bg-transparent";

const CLOSE_MESSAGES: Record<number, TranslationKey> = {
    4403: "browser.permissionDenied",
    4404: "browser.sessionNotFound",
    4011: "browser.backendUnreachable",
    4013: "browser.vncClosed",
};

/** 我們用到的 KasmVNC RFB 介面(vendored fork 是 untyped JS,見 vendor/kasm-novnc/README.md)。 */
type KasmRFB = {
    scaleViewport: boolean;
    resizeSession: boolean;
    background: string;
    clipboardUp: boolean;
    clipboardDown: boolean;
    clipboardSeamless: boolean;
    enableWebP: boolean;
    enableWebRTC: boolean;
    translateShortcuts: boolean;
    mouseButtonMapper: unknown;
    readonly keyboard: { enableIME: boolean } & Record<string, unknown>;
    focusOnClick: boolean;
    focus(): void;
    blur(): void;
    disconnect(): void;
    addEventListener(type: string, listener: (e: Event) => void): void;
    /** 要多大的桌面 / 畫面元素多大（`limited === false` = 後者，縮放用）。/ The desktop size to ask for, or the element's size for scaling. */
    _screenSize(limited?: boolean): ScreenSize;
    /** 視窗變大小時的處理：重算縮放，並（開著的話）向遠端要新的大小。/ The window-resize handler: rescale and, when on, ask the remote for the new size. */
    _windowResize(): void;
    /** 遠端桌面現在的大小。/ The remote desktop's size now. */
    readonly _fbWidth: number;
    readonly _fbHeight: number;
    readonly _display: { scale: number };
    /** 重算顯示比例（遠端畫面大小變了、視窗變了都會叫它）。/ Recomputes the display scale (called on a remote or window resize). */
    _updateScale(): void;
    /** 包著 canvas 的捲動容器。/ The scroll container around the canvas. */
    readonly _screen: HTMLElement;
};
type KasmRFBConstructor = new (
    target: HTMLElement,
    touchInput: HTMLTextAreaElement,   // 比 stock noVNC 多的參數:IME/行動鍵盤輸入用的隱形 textarea
    urlOrChannel: string | WebSocket,
    options?: { shared?: boolean },
) => KasmRFB;

// 動態載入 vendored client:它的 util/browser.js 在 import 當下就碰 document/window,
// 靜態 import 會炸 SSR prerender;順便把 ~700KB 的 client 從頁面 bundle 拆出去。
// mousebuttonmapper 與 rfb 同一個 import graph(rfb 自己也 import 它),同 chunk。
let clientModulesPromise: Promise<[
    { default: unknown },
    { MouseButtonMapper: new () => { set(btn: number, xvnc: number): void }; XVNC_BUTTONS: Record<string, number> },
]> | null = null;
const loadClient = () => {
    if (!clientModulesPromise) {
        clientModulesPromise = Promise.all([
            import("@/vendor/kasm-novnc/core/rfb.js"),
            import("@/vendor/kasm-novnc/core/mousebuttonmapper.js"),
        ]) as NonNullable<typeof clientModulesPromise>;
    }
    return clientModulesPromise;
};

/**
 * Remote Browser (KasmVNC over the existing /ws).
 *
 * 握手:開 WS → 先送 {type:"auth",token}(沿用 FirstMessageAuthConsumer 慣例)→ 後端連上
 * KasmVNC 的 websocket、回 {type:"ready"} → 前端把「同一條已認證的 WS」交給 **KasmVNC 自家
 * noVNC fork** 的 RFB(stock noVNC 連 KasmVNC 是黑畫面,協定已分岔)→ 前端回 {type:"begin"},
 * 後端才開始 pump。之後畫面/輸入/剪貼簿/IME 全由 KasmVNC client ↔ server 端到端處理。
 */
export function RemoteBrowserPanel({
    serverId,
    username,
    onActiveChange,
    startUrl = null,
    autoStart = false,
    openRequest = null,
    onPhase,
    bare = false,
    visible = true,
    ime,
}: RemoteBrowserPanelProps) {
    const { t } = useI18n();
    const [phase, setPhase] = useState<RemoteBrowserPhase>("idle");
    const [error, setError] = useState<string | null>(null);
    // 開新分頁失敗之類、不會讓畫面停掉的訊息。/ Messages that don't stop the browser (e.g. a new tab failed).
    const [notice, setNotice] = useState<string | null>(null);
    // 下次開始時要打開的網頁（一開始的那個，或停掉後又要求的）。/ The page the next start opens.
    const nextUrlRef = useRef<string | null>(startUrl);
    // 這個 session 開放的剪貼簿方向（開始時後端回的；舊後端沒有這個欄位 = 雙向）。/ The clipboard direction this session allows.
    const clipboardRef = useRef<"both" | "to_remote" | "off">("both");
    // 桌面大小的上限（開始時後端回的網站設定；舊後端沒有 = 不縮）。/ The desktop size limit from the start answer (none from an older backend).
    const maxResolutionRef = useRef<number | null>(null);
    // 「解析度跟著視窗」：開 = 遠端改成畫面框的大小（原本的行為）；關 = 遠端固定一個大小，畫面在這邊縮放。留在這台裝置上。
    // dock 裡（bare）沒有顯示選單，一律跟著。
    // "Resolution follows the window": on = the remote takes the frame's size (the behaviour so far); off = the remote
    // keeps one size and the picture is zoomed here. Kept on this device. The dock (bare) has no Display menu: always on.
    const [followChoice, setFollowChoice] = useStoredChoice<"on" | "off">(FOLLOW_KEY, ["on", "off"], "on");
    const [fixedSize, setFixedSize] = useStoredChoice<FixedSizeId>(FIXED_SIZE_KEY, FIXED_SIZES, "1280x720");
    const follow = bare || followChoice === "on";
    const sizeRef = useRef({ follow, fixedSize });
    useLayoutEffect(() => {
        sizeRef.current = { follow, fixedSize };
    });
    // 外面帶來、還沒答應的網頁（按「開啟」或「先不要」之後就沒有了）。/ A page asked for from outside, not agreed to yet.
    const [askedUrl, setAskedUrl] = useState<string | null>(startUrl && !autoStart ? startUrl : null);
    const phaseRef = useRef<RemoteBrowserPhase>("idle");
    // 開著時要求的分頁：連上以後才開。/ Tabs asked for while starting, opened once connected.
    const queuedTabsRef = useRef<string[]>([]);
    // 路徑圖上這次要開的網頁與排隊的分頁數（畫面用；真正的值在上面兩個 ref）。/ What the path diagram shows: this start's page and the queue length.
    const [startedUrl, setStartedUrl] = useState<string | null>(null);
    const [queuedCount, setQueuedCount] = useState(0);
    const seenOpenRef = useRef<number>(openRequest?.n ?? 0);
    const [imeEnabled, setImeEnabled] = useState(true);   // 中文輸入預設開啟
    // 開起來的三步（後端報前兩步，第三步這裡自己知道）與這次開始的 id。/ The three start steps and this start's id.
    const [events, setEvents] = useState<BrowserStepEvent[]>([]);
    const progressIdRef = useRef<string | null>(null);
    const imeEnabledRef = useRef(true);

    const screenRef = useRef<HTMLDivElement | null>(null);
    // 遠端畫面外框（鍵盤彈起時畫面在裡面往上推）。/ The remote screen's frame (the picture moves up inside it while a keyboard is up).
    const frameRef = useRef<HTMLDivElement | null>(null);
    // 指標模式游標的位置（鍵盤彈起時用）。/ Pointer mode's cursor spot (used when a keyboard comes up).
    const pointYRef = useRef<number | null>(null);
    const keyboardInputRef = useRef<HTMLTextAreaElement | null>(null);
    const wsRef = useRef<WebSocket | null>(null);
    const rfbRef = useRef<KasmRFB | null>(null);
    const sessionIdRef = useRef<string | null>(null);
    const cleaningRef = useRef(false);
    const connectedRef = useRef(false);
    const userStoppedRef = useRef(false);

    // token 由 apiFetch 從 localStorage 取最新的（背景續期後 context 裡的不會更新）。/ apiFetch reads the live token.
    const postStop = useCallback((sid: string) => {
        return apiFetch(`/api/reverse/server/remote-browser/${sid}/stop`, {
            method: "POST",
            keepalive: true,
        }).catch(() => { });
    }, []);

    // 統一收尾:冪等。RFB 的 disconnect 事件、ws close、使用者 Stop 都走這裡。
    const cleanup = useCallback((notifyBackend: boolean) => {
        if (cleaningRef.current) return;
        cleaningRef.current = true;
        const sid = sessionIdRef.current;
        connectedRef.current = false;
        try { rfbRef.current?.disconnect(); } catch { /* noop */ }
        rfbRef.current = null;
        KasmUI.rfb = null;
        try { wsRef.current?.close(); } catch { /* noop */ }
        wsRef.current = null;
        if (notifyBackend && sid) postStop(sid);
        sessionIdRef.current = null;
        setPhase("idle");
        onActiveChange?.(false);
        cleaningRef.current = false;
    }, [postStop, onActiveChange]);

    const attachKasmClient = useCallback(async (ws: WebSocket) => {
        const screen = screenRef.current;
        const keyboardInput = keyboardInputRef.current;
        if (!screen || !keyboardInput) return;
        let RFB: KasmRFBConstructor;
        let mapperMod: Awaited<ReturnType<typeof loadClient>>[1];
        try {
            const [rfbMod, mbm] = await loadClient();
            RFB = rfbMod.default as KasmRFBConstructor;
            mapperMod = mbm;
        } catch {
            setError(t("browser.bundleLoadFailed"));
            cleanup(true);
            return;
        }
        // chunk 載入是 async:期間 WS 可能已關、或使用者已 Stop/重啟
        if (wsRef.current !== ws || ws.readyState !== WebSocket.OPEN) return;

        const rfb = new RFB(screen, keyboardInput, ws, { shared: true });   // 已開啟+已認證的 WS
        // 向遠端要的桌面大小不超過網站上限（等比縮小）；縮放照舊用畫面元素真正的大小，所以畫面還是塞滿框。
        // vendored 的 core 一行都不改，只在這個實例上包一層。要在打開 resizeSession 之前（它一打開就送一次）。
        // The desktop size asked of the remote stays within the site's limit (scaled down keeping its shape); scaling
        // still uses the element's real size, so the picture fills the frame. The vendored core is untouched: this
        // wraps the one instance, before resizeSession is switched on (which sends a request at once).
        const elementSize = rfb._screenSize.bind(rfb);
        rfb._screenSize = (limited?: boolean) => (limited === false ? elementSize(false) : requestedScreenSize(sizeRef.current.follow, elementSize(limited), sizeRef.current.fixedSize, maxResolutionRef.current));
        rfb.scaleViewport = true;       // 遠端畫面等比縮放填入面板
        rfb.resizeSession = true;       // KasmVNC 會把遠端桌面調成面板大小
        rfb.background = "#000";
        rfb.enableWebRTC = false;       // UDP/WebRTC 過不了我們的 WS 中繼,關掉免得它反覆嘗試
        rfb.enableWebP = true;          // 對齊 kasm 自家 standalone 預設
        // 剪貼簿照這個 session 開放的方向（後端回的 `clipboard`：網站上限與個人選擇取窄的；伺服器端也照同一個方向擋）。
        // The clipboard follows what this session allows (the backend's `clipboard`; the server enforces the same).
        const clip = clipboardRef.current;
        rfb.clipboardUp = clip !== "off";      // 剪貼簿:本機 → 遠端
        rfb.clipboardDown = clip === "both";   // 剪貼簿:遠端 → 本機
        // seamless 剪貼簿走 navigator.clipboard;Safari 已知會壞(KASM-960),照上游 UI 排除
        rfb.clipboardSeamless = clip === "both" && !(/^((?!chrome|android).)*safari/i.test(navigator.userAgent));
        rfb.translateShortcuts = true;  // macOS:Cmd+C/V 轉 Ctrl+C/V 給遠端
        // 滑鼠按鍵對映:rfb.js 預設 mouseButtonMapper=null,且 _handleMouse 對「每一個」滑鼠事件
        // 都先 .get(ev.button) —— 不設定的話所有滑鼠事件都 TypeError,滑鼠整個不能用。
        // 對映值照上游 app/ui.js initMouseButtonMapper 的預設。
        const { MouseButtonMapper, XVNC_BUTTONS } = mapperMod;
        const mapper = new MouseButtonMapper();
        mapper.set(0, XVNC_BUTTONS.LEFT_BUTTON);
        mapper.set(1, XVNC_BUTTONS.MIDDLE_BUTTON);
        mapper.set(2, XVNC_BUTTONS.RIGHT_BUTTON);
        mapper.set(3, XVNC_BUTTONS.BACK_BUTTON);
        mapper.set(4, XVNC_BUTTONS.FORWARD_BUTTON);
        rfb.mouseButtonMapper = mapper;
        // IME(預設開,可用面板按鈕切換)。setter 會順便 focus 到隱形 textarea。
        rfb.keyboard.enableIME = imeEnabledRef.current;
        // 修復 IME 重複輸出:keyboard.js 用「textarea 值 vs _lastKeyboardInput」差分決定送什麼;
        // compositionend 與最後一個 input 事件的先後順序因瀏覽器/輸入法而異,基準一旦沒跟上,
        // 下一次組字就會把整段舊值重送(測試 → 測試測試 → …)。每次組字結束後把值與基準
        // 一起歸零(deferred,讓同一輪殘餘的 input 事件先跑完;組字中則跳過,別打斷使用者)。
        keyboardInput.addEventListener("compositionend", () => {
            setTimeout(() => {
                const kb = rfb.keyboard as unknown as {
                    _imeInProgress?: boolean; _keyboardInputReset?: () => void;
                };
                if (!kb._imeInProgress) kb._keyboardInputReset?.();
            }, 0);
        });
        rfb.addEventListener("connect", () => {
            connectedRef.current = true;
            setEvents((prev) => [...prev, { step: "stream", state: "done", at: Date.now() }]);
            setPhase("connected");
            onActiveChange?.(true);
            // 觸控裝置：設定 IME 時 noVNC 會自己 focus（= 跳出鍵盤），連上時收回來；要打字按鍵盤按鈕。
            // Touch devices: setting the IME makes noVNC focus (= the keyboard pops up); take it back on connect.
            if (window.matchMedia("(pointer: coarse)").matches) { try { rfb.blur(); } catch { /* noop */ } } else { try { rfb.focus(); } catch { /* noop */ } }
        });
        rfb.addEventListener("disconnect", () => cleanup(true));
        rfbRef.current = rfb;
        KasmUI.rfb = rfb;   // keyboard.js 經 app/ui.js shim 讀 translateShortcuts(見 vendor README)
        // RFB 建構子把「attach 到 socket」排在下一個 tick(setTimeout 0)。把 begin 排進同一個
        // timer 佇列(必在其後執行),確保後端開始 pump 時 onmessage 已被 RFB 接管,不漏訊息。
        setTimeout(() => {
            if (wsRef.current === ws && ws.readyState === WebSocket.OPEN) {
                ws.send(JSON.stringify({ type: "begin" }));
            }
        }, 0);
    }, [cleanup, onActiveChange, t]);

    const startSession = useCallback(async () => {
        setError(null);
        setStartedUrl(nextUrlRef.current);
        setPhase("connecting");
        setEvents([]);
        const progressId = `rb-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
        progressIdRef.current = progressId;
        cleaningRef.current = false;
        userStoppedRef.current = false;
        connectedRef.current = false;
        loadClient().catch(() => { });   // 預熱 client chunk,與 start API 並行
        try {
            const res = await apiFetch(
                `/api/reverse/server/${serverId}/remote-browser/start`,
                { method: "POST", body: JSON.stringify({ username, progress_id: progressId, url: nextUrlRef.current ?? undefined }) },
            );
            if (!res.ok) {
                const data = await readJson(res);
                // 後端帶機器可讀 code 時用在地化訊息(如 device_offline),否則顯示原始錯誤。
                // Prefer the localized message when the backend sends a machine-readable code.
                const code = (data as { code?: string } | null)?.code;
                if (code === "device_offline") {
                    throw new Error(t("browser.deviceOffline"));
                }
                if (code === "device_changed") {
                    throw new Error(t("browser.deviceChanged"));
                }
                if (code === "bad_url") {
                    throw new Error(t("browser.badUrl"));
                }
                throw new Error(responseError(res, data, t("browser.startFailed")));
            }
            const data = await res.json();
            sessionIdRef.current = data.session_id;
            clipboardRef.current = data.clipboard === "off" || data.clipboard === "to_remote" ? data.clipboard : "both";
            maxResolutionRef.current = maxResolutionOf(data.max_resolution);
            setEvents((prev) => afterStart(prev, Date.now()));

            const ws = new WebSocket(`${getWsOrigin()}${data.ws_path}`);
            ws.binaryType = "arraybuffer";
            wsRef.current = ws;

            ws.onopen = () => {
                ws.send(JSON.stringify({
                    type: "auth",
                    // 從 localStorage 取最新的 token（背景續期後 context 裡的不會更新）。/ The live token, not the context's.
                    token: typeof window !== "undefined" ? localStorage.getItem("accessToken") : null,
                }));
            };
            // setup 階段:等後端 {type:"ready"} 再把 socket 交給 KasmVNC client。
            ws.onmessage = (ev) => {
                if (typeof ev.data !== "string") return;
                let msg: { type?: string };
                try { msg = JSON.parse(ev.data); } catch { return; }
                if (msg.type === "ready") {
                    ws.onmessage = null;      // 交棒給 KasmVNC client
                    void attachKasmClient(ws);
                }
            };
            ws.onerror = () => {
                if (!connectedRef.current) setError((e) => e || t("browser.wsError"));
            };
            ws.onclose = (ev) => {
                const wasConnected = connectedRef.current;
                if (!userStoppedRef.current && !wasConnected) {
                    setEvents((prev) => [...prev, { step: "stream", state: "failed", at: Date.now() }]);
                    const closeKey = CLOSE_MESSAGES[ev.code];
                    setError((e) => e || (closeKey ? t(closeKey) : t("browser.connectionClosed")));
                }
                cleanup(false);
            };
        } catch (err) {
            setError((err instanceof Error && err.message) || t("browser.unknownError"));
            cleanup(true);
        }
    }, [serverId, username, attachKasmClient, cleanup, t]);

    // 後端報的前兩步（只收這次開始的）。/ The backend's two steps, for this start only.
    const progressHandlers = useMemo(
        () => ({
            [NOTIFICATION_ACTIONS.REMOTE_BROWSER_PROGRESS]: (msg: NotificationPayload) => {
                if (!progressIdRef.current || msg.progress_id !== progressIdRef.current) return;
                if (!(BROWSER_STEPS as readonly string[]).includes(msg.step)) return;
                setEvents((prev) => [...prev, { ...(msg as unknown as BrowserStepEvent), at: Date.now() }]);
            },
        }),
        [],
    );
    useNotificationHandlers(progressHandlers);

    const stopSession = useCallback(() => {
        userStoppedRef.current = true;
        queuedTabsRef.current = [];
        setQueuedCount(0);
        cleanup(true);
    }, [cleanup]);

    // 狀態給外面（dock 分頁的點）也給下面的 effect 讀。/ Phase for the parent (the dock's dot) and the effects below.
    useEffect(() => {
        phaseRef.current = phase;
        onPhase?.(phase);
    }, [phase, onPhase]);

    // 在同一個瀏覽器開新分頁（後端經 DevTools 開）。失敗不會停掉瀏覽器，只說一聲。
    // A new tab in this browser (the backend opens it over DevTools). A failure only says so; the browser stays.
    const openTab = useCallback(async (url: string) => {
        const sid = sessionIdRef.current;
        if (!sid) return;
        setNotice(null);
        try {
            const res = await apiFetch(`/api/reverse/server/remote-browser/${sid}/open`, { method: "POST", body: JSON.stringify({ url }) });
            if (!res.ok) {
                const data = await readJson(res);
                setNotice(t("browser.openTabFailed", { error: responseError(res, data, t("browser.unknownError")) }));
            }
        } catch {
            setNotice(t("browser.openTabFailed", { error: t("browser.unknownError") }));
        }
    }, [t]);

    // 要求打開另一個網頁：連著就開新分頁、正在開就排隊、停著就用它開始。
    // Another page asked for: a new tab when connected, queued while starting, a fresh start when stopped.
    useEffect(() => {
        if (!openRequest || openRequest.n === seenOpenRef.current) return;
        seenOpenRef.current = openRequest.n;
        if (phaseRef.current === "connected") void openTab(openRequest.url);
        else if (phaseRef.current === "connecting") {
            queuedTabsRef.current.push(openRequest.url);
            setQueuedCount(queuedTabsRef.current.length);
        }
        else {
            nextUrlRef.current = openRequest.url;
            void startSession();
        }
    }, [openRequest, openTab, startSession]);

    // 連上以後把排隊的分頁開起來。/ Open the queued tabs once connected.
    useEffect(() => {
        if (phase !== "connected") return;
        const queued = queuedTabsRef.current.splice(0);
        setQueuedCount(0);
        for (const url of queued) void openTab(url);
    }, [phase, openTab]);

    // 外面控制 IME 時跟著它。/ Follow an IME switch controlled from outside.
    useEffect(() => {
        if (ime === undefined) return;
        imeEnabledRef.current = ime;
        setImeEnabled(ime);
        const rfb = rfbRef.current;
        if (rfb) {
            setIme(rfb, ime);
        }
    }, [ime]);

    // 一掛上就開始（下一個 tick：React 開發模式先掛上又卸下時，第一次的會被取消，不會開兩個）。
    // Start right after mounting (next tick, so React's dev-mode mount-unmount-mount cancels the first and opens one).
    useEffect(() => {
        if (!autoStart) return;
        const id = setTimeout(() => {
            if (phaseRef.current === "idle") void startSession();
        }, 0);
        return () => clearTimeout(id);
        // 只在掛上時看一次。/ Only on mount.
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, []);

    // IME(中文/日文輸入法)模式:composition 事件經隱形 textarea 差分送往遠端。預設開啟。
    // 切換時把焦點交回 RFB(IME 開 → focus 到 textarea;關 → focus 到 canvas)。
    const toggleIme = useCallback(() => {
        setImeEnabled((prev) => {
            const next = !prev;
            imeEnabledRef.current = next;
            const rfb = rfbRef.current;
            if (rfb) {
                setIme(rfb, next);
            }
            return next;
        });
    }, []);

    // 心跳:讓後端 GC 能回收斷線的 session。後端 ping 會做健康檢查(SOCKS 代理死亡 → 404),
    // 收到 404 表示 session 已被回收 → 收掉畫面並顯示原因,而不是對著死掉的 canvas 一直續命。
    // Heartbeat with liveness: a 404 means the backend reaped the session (dead proxy) —
    // tear down the canvas and surface it instead of keeping a dead session alive.
    useEffect(() => {
        if (phase !== "connected") return;
        const id = setInterval(() => {
            const sid = sessionIdRef.current;
            if (!sid) return;
            apiFetch(`/api/reverse/server/remote-browser/${sid}/ping`, { method: "POST" }).then((res) => {
                if (res.status === 404) {
                    setError((e) => e || t("browser.sessionNotFound"));
                    cleanup(false);
                }
            }).catch(() => { });   // 暫時性網路錯誤不動作 / transient errors: no action
        }, 15000);
        return () => clearInterval(id);
    }, [phase, cleanup, t]);

    // 卸載 / 關閉分頁時收掉 session
    useEffect(() => {
        const onUnload = () => { const sid = sessionIdRef.current; if (sid) postStop(sid); };
        window.addEventListener("beforeunload", onUnload);
        return () => {
            window.removeEventListener("beforeunload", onUnload);
            cleanup(true);
        };
    }, [postStop, cleanup]);

    const active = phase === "connected";
    const busy = phase !== "idle";
    // 版面：面板裡 / 佔滿瀏覽器視窗 / 全螢幕（標題列收成頂端的連線列，畫面框 = 整個螢幕）。dock 裡（bare）沒有標題列，不提供。
    // The layout: in the panel, filling the browser window, or full screen (the header becomes the connection bar at
    // the top edge, so the picture frame is the whole screen). Not offered in the dock (bare): it has no header.
    const view = useImmersive(busy && !bare);
    // KasmVNC 的網頁端只聽視窗的 resize；拖分隔線、收側欄、佔滿視窗時視窗沒變，畫面框卻變了，所以框一變就告訴它
    // （重算縮放；桌機上順便向遠端要新的大小，觸控裝置的大小由 useKeyboardSteady 管）。
    // KasmVNC's web client only listens to the window's resize; dragging the divider, folding the sidebar or filling
    // the window changes the frame without one, so it is told whenever the frame changes (it rescales and, on
    // desktops, asks the remote for the new size; on touch devices useKeyboardSteady owns the remote size).
    useEffect(() => {
        const frame = frameRef.current;
        if (!active || !frame || typeof ResizeObserver === "undefined") return;
        const ro = new ResizeObserver(() => {
            try { rfbRef.current?._windowResize(); } catch { /* noop */ }
        });
        ro.observe(frame);
        return () => ro.disconnect();
    }, [active]);
    // 解析度鏈（顯示選單開著時量）。/ The resolution chain, measured while the Display menu is open.
    const [viewOpen, setViewOpen] = useState(false);
    const [chain, setChain] = useState<{ input: ChainInput; at: { x: number; y: number } | null; percent: number } | null>(null);
    const full = view.full;
    const measureChain = useCallback(() => {
        const rfb = rfbRef.current;
        const facts = measureScreen(frameRef.current);
        const remote = rfb && rfb._fbWidth > 0 && rfb._fbHeight > 0 ? { width: rfb._fbWidth, height: rfb._fbHeight } : null;
        const touch = window.matchMedia("(pointer: coarse)").matches;
        const wanted = facts.frame ? { width: Math.floor(facts.frame.width), height: Math.floor(facts.frame.height) } : null;
        const limited = wanted ? clampScreenSize({ w: wanted.width, h: wanted.height, scale: 0 }, maxResolutionRef.current) : null;
        // 觸控裝置上遠端的大小刻意不跟著每次變動（見 useKeyboardSteady），所以「要的」就是它現在的大小。
        // On touch devices the remote size deliberately does not follow every change, so "asked for" is what it has now.
        // 固定解析度：要的就是選的那個大小（夾在網站上限內）。/ Fixed size: what is asked for is the chosen size (within the site's limit).
        const chosen = requestedScreenSize(false, { w: 0, h: 0, scale: 0 }, sizeRef.current.fixedSize, maxResolutionRef.current);
        const fixedAsk = { width: chosen.w, height: chosen.h };
        const isFixed = !sizeRef.current.follow;
        const asked = isFixed ? fixedAsk : touch ? remote : limited && { width: limited.w, height: limited.h };
        setChain({
            input: { screen: facts.screen, ratio: facts.ratio, frame: facts.frame, asked, wanted: isFixed ? fixedSizeOf(sizeRef.current.fixedSize) : touch ? remote : wanted, remote, full, fixed: isFixed, hidpi: null },
            at: facts.at,
            percent: (rfb?._display.scale ?? 1) * 100,
        });
    }, [full]);
    useEffect(() => {
        if (!viewOpen) return;
        const id = setInterval(measureChain, 500);
        return () => clearInterval(id);
    }, [viewOpen, measureChain]);
    const noteKey = viewNoteKey(view.kind, view.keysLocked);
    // 手機兩指放大：遠端畫面把每個觸控都拿去操作遠端，放大到畫面塞滿螢幕就縮不回來。所以放大時遠端畫面暫時不收觸控
    // （交給瀏覽器縮回、捲動），半透明蓋板畫出放大倍數、目前位置與怎麼縮回去。
    // Pinch zoom on phones: the remote screen takes every touch for the remote side, so a page zoomed until the screen
    // fills the display could never zoom back. While zoomed the screen ignores touches (the browser gets them back to
    // zoom out and pan), and a normal-sized bar on top offers "Reset zoom".
    const zoom = useVisualZoom(busy);
    // 手機鍵盤彈起：遠端大小不變，畫面往上推到剛剛點的地方在鍵盤上方。/ Phone keyboard up: the remote keeps its size, the picture moves up so the tapped spot stays above the keyboard.
    // 觸控裝置：點畫面不再叫出鍵盤（標題列的鍵盤按鈕才會），預設「指標模式」（手指當觸控板）。
    // Touch devices: tapping the screen no longer brings up the keyboard (the header's keyboard button does), and the
    // default is pointer mode (the finger works like a touchpad).
    const coarse = useMediaQuery("(pointer: coarse)") === true;
    const narrow = useMediaQuery("(max-width: 639.98px)") === true;
    const [touchMode, setTouchMode] = useStoredChoice<TouchMode>(TOUCH_MODE_KEY, ["pointer", "touch"], "pointer");
    const pointerMode = active && coarse && touchMode === "pointer";
    // 固定解析度：畫面在這邊縮放（和遠端桌面同一個縮放模組）。滑鼠：移到邊緣就捲；觸控：兩指由下面的 hook 判斷，所以內建的觸控監聽不開。
    // Fixed size: the picture is zoomed here with the remote desktop's zoom module. A mouse pans by moving to an
    // edge; on touch devices the hooks below decide two-finger gestures, so the module's own touch listeners stay off.
    const fixed = active && !follow;
    const zoomOnRef = useRef(false);
    const rescaleRef = useRef<(() => void) | null>(null);
    const zoomApiRef = useRef<ZoomApi | null>(null);
    const padPlaceRef = useRef<(() => void) | null>(null);
    const bottomPadRef = useRef(0);
    useLayoutEffect(() => {
        zoomOnRef.current = fixed && !coarse;
    });
    const picZoom = useDesktopZoom(frameRef, () => rescaleRef.current?.(), () => zoomOnRef.current, { mode: "fit", percent: 100 });
    const zoomLayoutRef = useRef(picZoom.layout);
    useLayoutEffect(() => {
        zoomLayoutRef.current = picZoom.layout;
        zoomApiRef.current = fixed ? { pinch: picZoom.pinch, reveal: picZoom.reveal, panBy: picZoom.panBy } : null;
    });
    useTouchpad(pointerMode, screenRef, rfbRef, pointYRef, zoomApiRef, padPlaceRef);
    useFixedTouch(fixed && coarse && touchMode === "touch", screenRef, rfbRef, zoomApiRef);
    // 鍵盤彈起：跟著視窗時遠端大小不變、畫面往上推（useKeyboardSteady）；固定解析度時畫面排在鍵盤上方看得到的範圍（下面）。
    // Keyboard up: while following, the remote keeps its size and the picture is pushed up (useKeyboardSteady); with a
    // fixed size the picture is laid out in what stays visible above the keyboard (below).
    useKeyboardSteady(active && follow, frameRef, screenRef, rfbRef, pointerMode ? pointYRef : undefined);
    const zoomRestart = picZoom.restart;
    useEffect(() => {
        const rfb = rfbRef.current;
        const frame = frameRef.current;
        const screen = screenRef.current;
        if (!fixed || !rfb || !frame || !screen) return;
        const inner = rfb._screen;
        // noVNC 自己的縮放只有「塞進元素」；固定解析度時換成我們的排版（比例、平移）。vendored 的 core 不改，只包這個實例。
        // noVNC's own scaling only fits the element; with a fixed size our layout (scale and pan) replaces it. The vendored core is untouched: only this instance is wrapped.
        const original = rfb._updateScale;
        let shown = "";
        const rescale = () => {
            const width = rfb._fbWidth, height = rfb._fbHeight;
            if (!(width > 0 && height > 0)) return;
            // 遠端換了大小（剛要到固定的大小、換了另一個）：倍率回到起始值（手機上放大一級）。
            // The remote changed size (the fixed size just arrived, or another was chosen): back to the starting zoom (one step in on phones).
            if (shown !== `${width}x${height}`) {
                shown = `${width}x${height}`;
                zoomRestart();
            }
            const box = frame.getBoundingClientRect();
            const l = zoomLayoutRef.current({ width: box.width, height: Math.max(40, box.height - bottomPadRef.current) }, { width, height }, 1);
            rfb._display.scale = l.scale;
            inner.style.overflow = "hidden";
            inner.scrollLeft = l.ox;
            inner.scrollTop = l.oy;
            padPlaceRef.current?.();
        };
        rfb._updateScale = rescale;
        rescaleRef.current = rescale;
        // 設成 true 會立刻向遠端要一次（_screenSize 這時回的是固定的大小）。/ Setting it asks the remote at once (_screenSize answers the fixed size now).
        try { rfb.resizeSession = true; } catch { /* noop */ }
        rescale();
        return () => {
            rescaleRef.current = null;
            rfb._updateScale = original;
            inner.style.overflow = "auto";
            inner.scrollLeft = 0;
            inner.scrollTop = 0;
            screen.style.bottom = "";
            bottomPadRef.current = 0;
            // 回到跟著視窗（或換了固定大小）：再要一次，並讓 noVNC 重算縮放。/ Back to following (or another fixed size): ask again and let noVNC rescale.
            try { rfb.resizeSession = true; } catch { /* noop */ }
        };
    }, [fixed, fixedSize, zoomRestart]);
    useEffect(() => {
        const rfb = rfbRef.current;
        if (rfb && active) rfb.focusOnClick = !coarse;
    }, [active, coarse]);
    // 鍵盤開著沒（隱形輸入框有沒有焦點）。/ Whether the keyboard is up (the hidden input has focus).
    const [kbShown, setKbShown] = useState(false);
    useEffect(() => {
        const el = keyboardInputRef.current;
        if (!el || !active) return;
        const on = () => setKbShown(true), off = () => setKbShown(false);
        el.addEventListener("focus", on);
        el.addEventListener("blur", off);
        return () => { el.removeEventListener("focus", on); el.removeEventListener("blur", off); };
    }, [active]);
    const toggleKeyboard = () => {
        const rfb = rfbRef.current;
        if (!rfb) return;
        if (kbShown) rfb.blur(); else rfb.focus();
    };
    // 固定解析度 + 鍵盤：畫面元素的底邊收到鍵盤上方（遠端大小不變），游標 / 平移照縮放模組。
    // Fixed size with a keyboard up: the screen element ends above the keyboard (the remote keeps its size).
    const kbInset = useKeyboardInset(fixed && coarse && kbShown, frameRef);
    useLayoutEffect(() => {
        const screen = screenRef.current;
        if (!fixed || !screen || kbInset === bottomPadRef.current) return;
        bottomPadRef.current = kbInset;
        screen.style.bottom = kbInset ? `${kbInset}px` : "";
        rescaleRef.current?.();
    });
    const [hintSeen, setHintSeen] = useStoredChoice<"0" | "1">("telepy.browserPointerHintSeen", ["0", "1"], "0");
    const zoomed = busy && isZoomed(zoom?.scale);

    // 裝置自己在聽的 port：停著時列在開始畫面，開著時在標題列的「Port」。dock 裡（bare）不列，網路頁自己有。
    // The device's own ports: on the start screen while stopped, behind the header's "Ports" while running. Not in the
    // dock (bare): the Network page lists them itself.
    const [portsOpen, setPortsOpen] = useState(false);
    const ports = useDevicePorts(serverId, username, !bare && visible && (phase === "idle" || portsOpen));
    const openPort = useCallback((url: string) => {
        setPortsOpen(false);
        if (phaseRef.current === "connected") void openTab(url);
        else if (phaseRef.current === "connecting") {
            queuedTabsRef.current.push(url);
            setQueuedCount(queuedTabsRef.current.length);
        } else {
            nextUrlRef.current = url;
            void startSession();
        }
    }, [openTab, startSession]);
    // 執行中的「Port」選單：只開分頁（或排隊），絕不啟動新的瀏覽器——點了以後在等確認時瀏覽器斷了，晚到的答案不該又開一個。
    // The running "Ports" menu only opens a tab (or queues one), never starts a browser: if the browser was lost while a
    // click waited for its check, the late answer must not start another.
    const openPortAsTab = useCallback((url: string) => {
        if (phaseRef.current === "connected" || phaseRef.current === "connecting") openPort(url);
        else setPortsOpen(false);
    }, [openPort]);
    // 固定大小的選項：比網站上限大的不列（第一個一定在，超過時會被等比縮小）。/ The fixed sizes on offer: none above the site's limit (the first always stays, scaled down if it must be).
    const maxNow = active ? maxResolutionRef.current : null;
    const fixedChoices = FIXED_SIZES.filter((id, i) => i === 0 || !maxNow || fixedSizeOf(id).width <= maxNow);
    const run: RunPhase = phase === "connected" ? "done" : phase === "connecting" ? "running" : error ? "failed" : "idle";
    const stepList = (
        <ProgressSteps
            planning={run === "idle"}
            aria-label={t("browser.step.title")}
            steps={browserSteps(run === "idle" ? [] : events, run).map((v) => {
                const line = browserLine(v);
                return { id: v.id, state: v.state, event: v.event, title: t(`browser.step.${v.id}` as TranslationKey, { username }), line: t(line.key, { username, ...line.vars }) };
            })}
        />
    );

    // 路徑圖：開始畫面上全灰（說明），開始後同一張圖在啟動卡片裡跟著步驟亮起，最左邊是這次要開的網頁。失敗時留在開始畫面、停在那一步。
    // The path diagram: grey on the start screen (the explanation); after Start the same diagram lights up in the starting
    // card, with this start's page on the left. After a failure it stays on the start screen, stopped on that step.
    const nameOfPort = (port: number) => {
        const p = ports.data?.ports.find((x) => x.port === port);
        // 背景確認拿到的標題優先（8006 的 noVNC 不該叫 Proxmox）。/ A check's title first (8006's noVNC isn't "Proxmox").
        const checked = ports.checks.results.get(port);
        return p ? portName(checked ? applyCheck(p, checked) : p, serviceName) : serviceName(port);
    };
    const path = (
        <BrowserStartPath
            username={username}
            steps={browserSteps(run === "idle" ? [] : events, run)}
            target={run === "idle" ? null : startTarget(startedUrl, nameOfPort)}
            queued={queuedCount}
        />
    );
    // 「直接開始」永遠是新分頁；失敗後步驟下面的「再試一次」= 同一個網頁再來一次。
    // "Start right away" is always a new tab; "Try again" under the failed steps retries the same page.
    const startDirect = () => {
        setAskedUrl(null);
        nextUrlRef.current = null;
        void startSession();
    };
    // 答應外面帶來的網頁；「先不要」= 當作沒有這個要求。/ Agree to the page asked for from outside; "Not now" drops it.
    const openAsked = () => {
        nextUrlRef.current = askedUrl;
        setAskedUrl(null);
        void startSession();
    };
    const dismissAsked = () => {
        nextUrlRef.current = null;
        setAskedUrl(null);
    };

    return (
        <CoverHost covering={view.covering} className={cn("flex flex-col bg-card overflow-hidden", view.covering ? "fixed inset-0 z-40" : "relative h-full w-full shadow-xl")} data-browser-view={view.mode}>
            {/* Header（全螢幕時是頂端的連線列）/ the header, a connection bar at the top edge in full screen */}
            {!bare && <ConnectionBar
                full={view.full}
                // 面板裡：這一列自己是 container，文字標籤看的是面板的寬度（rem），不是視窗（側欄旁、字級放大時面板比視窗窄得多）；
                // 還是放不下就換行，不讓按鈕跑出去。全螢幕時不能是 container（外層是 fit-content，寬度會塌成 0）。
                // In the panel this row is its own container: labels follow the panel's width in rem, not the window's
                // (beside the sidebar and at a large display size the panel is much narrower), and what still does not
                // fit wraps instead of leaving the edge. Not a container in full screen: the bar is fit-content and
                // would collapse to nothing.
                className={cn("flex flex-wrap items-center gap-2 p-2 px-3 border-b border-border", view.full ? "justify-center" : "@container bg-muted/40")}
                note={noteKey ? t(noteKey) : null}
                onHidden={() => { if (!window.matchMedia("(pointer: coarse)").matches) { try { rfbRef.current?.focus(); } catch { /* noop */ } } }}
            >
                <MonitorPlay size={18} className="text-muted-foreground shrink-0" />
                <span className={cn("flex-1 text-sm font-semibold tracking-tight text-foreground", busy && "max-sm:sr-only @max-2xl:sr-only")}>
                    {t("browser.title")}
                </span>
                {busy && !view.full && <span className="flex-1 @2xl:hidden" />}
                {busy && (
                    // 手機：底部面板（背景鎖住、不會滑到整頁，整頁一捲動網址列伸縮就會讓遠端跟著改大小而閃爍）；寬螢幕：彈出框。
                    // Phones: a bottom sheet (the page behind is locked, so a swipe can't scroll it — scrolling the page
                    // moves the address bar, resizes the panel and made the remote flicker); wide screens: a popover.
                    narrow ? (
                        <>
                            <Button variant="outline" size="sm" className="h-8 gap-1" title={t("browser.ports.buttonTitle")} aria-label={t("browser.ports.button")} onClick={() => setPortsOpen(true)}>
                                <Network size={14} />
                            </Button>
                            <Modal isOpen={portsOpen} onClose={() => setPortsOpen(false)} title={t("browser.ports.title")} icon={<Network />} size="2xl" bodyClassName="p-0">
                                <DevicePorts serverId={serverId} username={username} data={ports.data} loading={ports.loading} error={ports.error} onRefresh={ports.refresh} onOpen={openPortAsTab} checks={ports.checks} running headless className="border-0 bg-transparent" />
                            </Modal>
                        </>
                    ) : (
                        <Popover open={portsOpen} onOpenChange={setPortsOpen}>
                            <PopoverTrigger asChild>
                                <Button variant="outline" size="sm" className="h-8 gap-1" title={t("browser.ports.buttonTitle")}>
                                    <Network size={14} /> <span className="max-sm:sr-only @max-2xl:sr-only">{t("browser.ports.button")}</span>
                                </Button>
                            </PopoverTrigger>
                            <PopoverContent align="end" className="w-[min(46rem,calc(100vw-2rem))] max-h-[70vh] overflow-auto p-0">
                                <DevicePorts serverId={serverId} username={username} data={ports.data} loading={ports.loading} error={ports.error} onRefresh={ports.refresh} onOpen={openPortAsTab} checks={ports.checks} running className="border-0 bg-transparent" />
                            </PopoverContent>
                        </Popover>
                    )
                )}
                {active && coarse && (
                    <>
                        <Button
                            variant={kbShown ? "default" : "outline"}
                            size="icon"
                            className="h-8 w-8"
                            // 按鈕上按下時別把焦點搶走，鍵盤才不會先收再開。/ Keep focus where it is on press, so the keyboard doesn't close and reopen.
                            onPointerDown={(e) => e.preventDefault()}
                            onClick={toggleKeyboard}
                            aria-label={t(kbShown ? "browser.keyboard.hide" : "browser.keyboard.show")}
                            title={t(kbShown ? "browser.keyboard.hide" : "browser.keyboard.show")}
                            aria-pressed={kbShown}
                        >
                            <Keyboard size={16} />
                        </Button>
                        <Button
                            variant="outline"
                            size="icon"
                            className="h-8 w-8"
                            onClick={() => setTouchMode(touchMode === "pointer" ? "touch" : "pointer")}
                            aria-label={t(touchMode === "pointer" ? "browser.touch.pointerOn" : "browser.touch.touchOn")}
                            title={t(touchMode === "pointer" ? "browser.touch.pointerOn" : "browser.touch.touchOn")}
                        >
                            {touchMode === "pointer" ? <MousePointer2 size={16} /> : <Hand size={16} />}
                        </Button>
                    </>
                )}
                {/* IME：手機上一定要開（螢幕鍵盤只能從隱形輸入框打字），所以只有桌機給開關。
                    IME: always on for touch devices (the on-screen keyboard can only type through the hidden input), so only desktops get the switch. */}
                {active && !coarse && (
                    <Button
                        variant={imeEnabled ? "default" : "outline"}
                        size="sm"
                        onClick={toggleIme}
                        className="h-8 gap-1"
                        title={t("browser.imeTitle")}
                    >
                        <Languages size={14} /> IME
                    </Button>
                )}
                {active && (
                    <DropdownMenu open={viewOpen} onOpenChange={(o) => { if (o) measureChain(); setViewOpen(o); }}>
                        <DropdownMenuTrigger asChild>
                            <Button variant="outline" size="icon" className="h-8 w-8" title={t("desktop.display.menu")} aria-label={t("desktop.display.menu")}>
                                <Scaling size={16} />
                            </Button>
                        </DropdownMenuTrigger>
                        <DropdownMenuContent align="end" collisionPadding={8} className="w-[min(20rem,calc(100vw-1rem))]">
                            <DropdownMenuLabel>{t("desktop.display.menu")}</DropdownMenuLabel>
                            {/* 跟著視窗 / 固定解析度（選了不關選單：下面的鏈會跟著變）。/ Follow the window or a fixed size; the menu stays open so the chain below can be watched changing. */}
                            <DropdownMenuCheckboxItem checked={follow} onCheckedChange={(on) => setFollowChoice(on ? "on" : "off")} onSelect={(e) => e.preventDefault()}>
                                {t("remoteView.follow.label")}
                            </DropdownMenuCheckboxItem>
                            {!follow && (
                                <>
                                    <DropdownMenuRadioGroup value={fixedSize} onValueChange={(v) => setFixedSize(v as FixedSizeId)} className="grid grid-cols-3 px-1">
                                        {fixedChoices.map((id) => (
                                            <DropdownMenuRadioItem key={id} value={id} onSelect={(e) => e.preventDefault()} className="justify-center px-1 font-mono text-xs data-[state=checked]:bg-muted [&>span:first-child]:hidden">
                                                {id.replace("x", "×")}
                                            </DropdownMenuRadioItem>
                                        ))}
                                    </DropdownMenuRadioGroup>
                                    {/* 觸控裝置的縮放鈕在畫面上（− / % / + / 100%），選單裡不重複（選單在手機上已經很長）。
                                        Touch devices have the zoom pill on the picture (− / % / + / 100%); the menu, long enough on a phone, does not repeat it. */}
                                    {!coarse && <div className="flex items-center gap-1 px-2 py-1" role="group" aria-label={t("desktop.zoom.label")}>
                                        <button type="button" className={ZOOM_BTN} onClick={picZoom.zoomOut} disabled={!picZoom.info.canZoomOut} aria-label={t("desktop.zoom.out")} title={t("desktop.zoom.out")}>
                                            <Minus size={15} aria-hidden />
                                        </button>
                                        <span className="min-w-12 text-center font-mono text-sm tabular-nums text-foreground" aria-live="polite">{picZoom.info.percent}%</span>
                                        <button type="button" className={ZOOM_BTN} onClick={picZoom.zoomIn} disabled={!picZoom.info.canZoomIn} aria-label={t("desktop.zoom.in")} title={t("desktop.zoom.in")}>
                                            <Plus size={15} aria-hidden />
                                        </button>
                                        <span className="flex-1" />
                                        <Button size="xs" variant={picZoom.info.mode === "fit" ? "secondary" : "outline"} onClick={() => picZoom.setMode("fit")}>{t("desktop.display.scale.fit")}</Button>
                                        <Button size="xs" variant={picZoom.info.mode === "actual" ? "secondary" : "outline"} onClick={() => picZoom.setMode("actual")}>100%</Button>
                                    </div>}
                                </>
                            )}
                            <DropdownMenuSeparator />
                            <DropdownMenuLabel className="text-xs text-muted-foreground">{t("remoteView.chain.title")}</DropdownMenuLabel>
                            {chain && <ResolutionChain input={chain.input} at={chain.at} percent={chain.percent} max={maxResolutionRef.current} className="px-2 pb-1.5" />}
                            <DropdownMenuSeparator />
                            <DropdownMenuCheckboxItem checked={view.full} onCheckedChange={(on) => (on ? view.enterFull() : view.exitFull())}>
                                {t("desktop.fullscreen")}
                            </DropdownMenuCheckboxItem>
                            <DropdownMenuCheckboxItem checked={view.fill} onCheckedChange={view.setFill} disabled={view.kind === "native" || view.kind === "window"}>
                                {t("desktop.display.fill")}
                            </DropdownMenuCheckboxItem>
                        </DropdownMenuContent>
                    </DropdownMenu>
                )}
                {active && view.mode === "fill" && (
                    <Button variant="secondary" size="sm" className="h-8 gap-1" onClick={() => view.setFill(false)} title={t("desktop.display.fillExit")} aria-label={t("desktop.display.fillExit")}>
                        <Shrink size={14} /> <span className="max-sm:sr-only @max-2xl:sr-only">{t("desktop.display.fillExit")}</span>
                    </Button>
                )}
                {active && (
                    <Button variant={view.full ? "secondary" : "outline"} size={view.full ? "sm" : "icon"} className={cn("h-8", view.full ? "gap-1" : "w-8")} onClick={view.toggleFull} title={t(view.full ? "desktop.exitFullscreen" : "desktop.fullscreen")} aria-label={t(view.full ? "desktop.exitFullscreen" : "desktop.fullscreen")}>
                        {view.full ? <Minimize2 size={14} /> : <Maximize2 size={16} />}
                        {view.full && <span className="max-sm:sr-only @max-2xl:sr-only">{t("desktop.exitFullscreen")}</span>}
                    </Button>
                )}
                {/* 停著時開始按鈕在下面的「直接開始」，標題列不再放一顆。/ While stopped, Start sits in "Start right away" below, not here too. */}
                {/* 啟動中 = 取消（還沒有畫面可停），開好後 = 停止。/ Starting = Cancel (nothing to stop yet), running = Stop. */}
                {busy && (active ? (
                    <Button variant="destructive" size="sm" onClick={stopSession} className="h-8 gap-1">
                        <MonitorX size={14} /> <span className="max-sm:sr-only @max-2xl:sr-only">{t("browser.stopSession")}</span>
                    </Button>
                ) : (
                    <Button variant="outline" size="sm" onClick={stopSession} className="h-8 gap-1">
                        <X size={14} /> {t("common.cancel")}
                    </Button>
                ))}
            </ConnectionBar>}

            {/* 第一次用指標模式：一行說明手勢，看過就收。/ First time in pointer mode: one line of gestures, dismissed for good. */}
            {pointerMode && hintSeen === "0" && (
                <div role="status" className="flex items-start gap-2 border-b border-border bg-card px-3 py-2 text-xs text-muted-foreground">
                    <MousePointer2 size={14} className="mt-0.5 shrink-0 text-primary" aria-hidden />
                    <span className="min-w-0 flex-1">{t("browser.touch.hint")}</span>
                    <button type="button" onClick={() => setHintSeen("1")} aria-label={t("common.close")} className="rounded p-0.5 hover:bg-muted hover:text-foreground">
                        <X size={14} />
                    </button>
                </div>
            )}

            {error && (
                <div className="p-3 m-3 bg-destructive/10 border border-destructive/20 text-destructive text-sm rounded-md flex items-start gap-2">
                    <AlertCircle size={16} className="mt-0.5 shrink-0" />
                    <span>{error}</span>
                </div>
            )}
            {notice && (
                <div role="status" className="mx-3 mt-2 flex items-start gap-2 rounded-md border border-warning/30 bg-warning/10 px-3 py-2 text-sm text-foreground">
                    <AlertCircle size={16} className="mt-0.5 shrink-0 text-warning" />
                    <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{notice}</span>
                    <button type="button" onClick={() => setNotice(null)} aria-label={t("common.close")} className="rounded p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground">
                        <X size={14} />
                    </button>
                </div>
            )}

            {/* 還沒開始 / 開始失敗：會做的三步（失敗時停在哪一步），加上開始 / 再試一次。
                Idle or failed: the three steps (where it stopped, after a failure) and start / try again. */}
            {phase === "idle" && (
                <div className="flex-1 overflow-auto p-4">
                    {/* 48rem：「這台裝置上」的格子要放得下服務小圖和「:10443 🔒 僅限裝置」兩欄並排。/ 48rem: room for two columns of port tiles with their drawings. */}
                    <div className="mx-auto max-w-3xl space-y-4">
                        {!error && (
                            <div className="mx-auto max-w-md space-y-1 text-center">
                                <h3 className="text-lg text-foreground">{t("browser.idleTitle")}</h3>
                                <p className="text-sm text-muted-foreground">{t("browser.idleBody", { username })}</p>
                            </div>
                        )}
                        {path}
                        {error && (
                            <>
                                {stepList}
                                <div className="text-center">
                                    <Button variant="outline" onClick={() => void startSession()}>{t("browser.tryAgain")}</Button>
                                </div>
                            </>
                        )}
                        {/* 網址帶來的網頁（不是 Telepy 自己的按鈕要的）：先讓人看到要開什麼、從哪裡開，答應了才開始。
                            A page asked for by the address (not by Telepy's own button): show what would open and from where; nothing starts until agreed. */}
                        {askedUrl && !error && (
                            <div className="rounded-lg border border-primary/40 bg-primary/5 px-3 py-3" role="group" aria-label={t("browser.link.title")}>
                                <h4 className="text-sm font-medium text-foreground">{t("browser.link.title")}</h4>
                                <p className="mt-1 break-all font-mono text-sm text-foreground">{askedUrl}</p>
                                <p className="mt-1 text-xs text-muted-foreground">{t("browser.link.body", { username })}</p>
                                <div className="mt-3 flex flex-wrap gap-2">
                                    <Button onClick={openAsked} className="gap-1">
                                        <MonitorPlay size={14} /> {t("browser.link.open")}
                                    </Button>
                                    <Button variant="ghost" onClick={dismissAsked}>{t("browser.link.dismiss")}</Button>
                                </div>
                            </div>
                        )}
                        {/* 兩種開始方式，二選一：直接開始（新分頁），或點裝置上的一個 port。dock 裡（bare）只有第一種。
                            Two ways to start, either one: right away (a new tab), or by clicking a port on the device. The dock (bare) has only the first. */}
                        {/* 窄的時候（手機直式）置中堆疊，寬的時候一列。/ Centred and stacked when narrow (a phone held upright), one row when wide. */}
                        <div className="@container rounded-lg border border-border bg-background/60 px-3 py-3">
                        <div className="flex flex-col items-center gap-2 text-center @md:flex-row @md:gap-3 @md:text-left">
                            <MonitorPlay size={18} className="hidden shrink-0 text-muted-foreground @md:block" aria-hidden />
                            <div className="min-w-0 @md:flex-1">
                                <h4 className="text-sm font-medium text-foreground">{t("browser.start.directTitle")}</h4>
                                <p className="text-xs text-muted-foreground">{t("browser.start.directBody")}</p>
                            </div>
                            <Button onClick={startDirect} className="gap-1">
                                <MonitorPlay size={14} /> {t("browser.startBrowser")}
                            </Button>
                        </div>
                        </div>
                        {!bare && (
                            <>
                                <div className="flex items-center gap-3 text-xs text-muted-foreground" aria-hidden="true">
                                    <span className="h-px flex-1 bg-border" />
                                    {t("browser.start.or")}
                                    <span className="h-px flex-1 bg-border" />
                                </div>
                                <DevicePorts serverId={serverId} username={username} data={ports.data} loading={ports.loading} error={ports.error} onRefresh={ports.refresh} onOpen={openPort} checks={ports.checks} />
                            </>
                        )}
                    </div>
                </div>
            )}

            {/* VNC viewport area — mounted while connecting/connected so the client has a sized div.
                Loading spinner overlays it until the RFB 'connect' event fires. */}
            {busy && (
                <div ref={frameRef} className="flex-1 min-h-0 relative overflow-hidden bg-black">
                    <div ref={screenRef} className={cn("absolute inset-0", zoomed && "pointer-events-none [&_*]:pointer-events-none")} data-zoomed={zoomed || undefined}>
                    </div>
                    {/* IME / 行動鍵盤輸入用的隱形 textarea（對齊 kasm vnc.html 的 #noVNC_keyboardinput）：要可聚焦（不能 display:none）。
                        桌機：擺在畫面中段，IME 候選窗出現在內容附近。觸控裝置：釘在視窗頂端 —— 鍵盤彈起時瀏覽器會把有焦點的欄位捲進
                        看得到的範圍，放在畫面中段就會被鍵盤蓋到、整頁被往上捲（頂端的工具列被擋住一截）；放在頂端永遠看得到，就不捲。
                        也不放在會被往上推的畫面元素裡。
                        The hidden textarea for IME / mobile keyboard input (kasm's #noVNC_keyboardinput): focusable, never
                        display:none. Desktops: mid-picture, so IME candidates appear near the content. Touch devices: pinned
                        to the window's top — a browser scrolls the focused field into view when a keyboard opens, and one
                        placed mid-picture ended up under the keyboard, so the whole page was scrolled up and the toolbar at
                        the top was cut; at the top it is always visible and nothing scrolls. It also stays out of the
                        screen element, which is pushed up while a keyboard is open. */}
                    <textarea
                        ref={keyboardInputRef}
                        autoCapitalize="off"
                        autoComplete="off"
                        spellCheck={false}
                        tabIndex={-1}
                        className={cn("h-0 w-0 resize-none overflow-hidden border-0 bg-transparent p-0 text-transparent caret-transparent outline-none", coarse ? "fixed left-0 top-0" : "absolute")}
                        style={coarse ? undefined : { left: "35%", top: "40%" }}
                    />
                    {fixed && coarse && <ZoomControl zoom={picZoom} pointer={pointerMode} />}
                    {!active && (
                        <div className="absolute inset-0 overflow-auto bg-black/80 p-2 sm:p-4">
                            <div className="mx-auto mt-[6vh] max-w-2xl space-y-4 rounded-xl border border-border bg-card p-3 shadow-dialog sm:p-4" role="status">
                                <p className="text-sm text-foreground">{t("browser.starting")}</p>
                                {path}
                                {stepList}
                            </div>
                        </div>
                    )}
                </div>
            )}
            {zoomed && zoom && typeof document !== "undefined" && createPortal(<ZoomOverlay zoom={zoom} />, document.body)}
        </CoverHost>
    );
}
