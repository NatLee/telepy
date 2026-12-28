"use client";

/**
 * 網頁內 RustDesk 的畫面：vendored 的 RustDesk web core 在這一頁裡解碼（WebCodecs），Telepy 只中繼。
 * - 核心是 window 上的全域物件（`setByName` / `onVideoFrame` …），一頁同時只能有一個 RustDesk 畫面。
 * - 連線流程：`option` custom-rendezvous-server = 這個 session 的 wss 網址（核心會把它當 proxy，id 與 relay 都連
 *   同一條；後端看第一則訊息分角色）→ `session_add_sync {id: 目標位址, password}` → `session_start`。
 *   密碼由核心在瀏覽器裡做雜湊挑戰，不會送到 Telepy。不加密的直連會跳 msgbox，這裡自動確認（隧道本身加密）。
 * - 影像：`onVideoFrame(display, VideoFrame)` 畫到 canvas，`onRgba` 備援；canvas 等比縮進框裡，滑鼠座標除以比例。
 * - 縮放（useDesktopZoom）：解析度由遠端決定（網頁核心沒有實作改解析度），只在瀏覽器裡縮放 —— 塞進框裡 / 只縮不放 /
 *   1:1 / 自訂百分比，工具列與手機上的 − / % / + 都能改，雙指捏合 / 拖曳；canvas 放在裁切框裡、往左上挪平移量。
 * - 鍵盤：焦點放在隱藏的 textarea（輸入法才能組字），按鍵走 `input_key`（legacy 鍵名），組好的字走 `input_string`。
 * - 游標：`cursor_data`（RGBA）→ data URL → CSS cursor，`cursor_id` 切換。
 * - 觸控裝置：和 guacd 的畫面一樣 —— 點畫面不叫出鍵盤（工具列的鍵盤鈕才會），鍵盤開著時上方有一排補充鍵
 *   （修飾鍵是每個鍵附帶的旗標），「指標模式」（useDesktopPad）把手指當觸控板、游標用遠端給的圖自己畫。
 * - 聲音：核心自己解（WebCodecs Opus → AudioContext）。關掉 = 這台的 `disable-audio`（登入時就請裝置別送，不是只靜音）；
 *   連線中切換走 `option:toggle`，核心會送 option 給裝置並靜音 / 取消靜音。掛著的期間 lib/soundTap 的
 *   `installRustDeskTap` 包住 AudioContext / AudioDecoder：核心拿到頁面在點擊裡解鎖過的共用 context（不然它在 WebSocket
 *   訊息裡才建，Safari 會擋），每塊解出來的聲音量峰值，`onSound` 回報給 lib/desktopSound。
 * - 剪貼簿：start 回的方向（使用者的選擇套上站台上限）在這裡套用——off = 這台的 `disable-clipboard`，
 *   to_remote = 本機照送、遠端複製的不收。資料流是 RustDesk 的（端對端或 Direct IP），後端管不到。
 * In-browser RustDesk: the vendored core decodes in this page, Telepy relays. See `lib/rustdesk.ts`.
 */
import React, { forwardRef, useEffect, useImperativeHandle, useLayoutEffect, useRef, useState } from "react";
import { MousePointerClick } from "lucide-react";
import { getWsOrigin } from "@/lib/wsCommon";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { DesktopFailure } from "@/lib/desktop";
import { keepTypingFocus, settledBlur } from "@/lib/desktopFocus";
import type { StreamStats } from "@/lib/desktopStats";
import { EMPTY_SNAPSHOT, type SoundSnapshot } from "@/lib/desktopSound";
import { installRustDeskTap, sameSnapshot, SoundTap } from "@/lib/soundTap";
import { useDesktopZoom, type ZoomInfo } from "@/hooks/useDesktopZoom";
import type { ZoomCommands } from "@/components/desktop/DesktopViewer";
import type { DisplayPrefs } from "@/lib/desktopDisplay";
import { ZoomControl } from "@/components/desktop/ZoomControl";
import { useDesktopPad, type PadSink } from "@/hooks/useDesktopPad";
import { useMediaQuery } from "@/hooks/useMediaQuery";
import { useDesktopKeys } from "@/hooks/useDesktopKeys";
import { useKeyboardInset } from "@/hooks/useKeyboardInset";
import { isMod, type DesktopKey } from "@/lib/desktopKeys";
import { DesktopKeyBar } from "@/components/desktop/DesktopKeyBar";
import {
    classifyMsgbox,
    inputKeyJson,
    keyNameFor,
    loadRustDeskCore,
    mouseButtonName,
    mouseJson,
    parsePeerInfo,
    peerIdFor,
    qualityToStats,
    rustdeskSocketFailure,
    rustdeskWsUrl,
    wheelSteps,
    type RustDeskCore,
    type RustDeskPeerInfo,
    type RustDeskStart,
} from "@/lib/rustdesk";

export interface RustDeskViewerHandle {
    disconnect: () => void;
    typeText: (text: string) => void;
    sendCtrlAltDel: () => void;
    switchDisplay: (index: number) => void;
    /** RustDesk 自己的畫質檔。/ RustDesk's own quality profile. */
    setQuality: (quality: RustDeskQuality) => void;
    focus: () => void;
    /** 叫出 / 收起螢幕鍵盤（觸控裝置；要在點擊裡呼叫）。/ Show or hide the on-screen keyboard (touch devices; call it inside the tap). */
    toggleKeyboard: () => void;
    /** 在點擊裡呼叫：讓被自動播放限制擋住的聲音動起來。/ From a click: let sound the browser held back play. */
    resumeSound: () => void;
    /** 工具列的縮放。/ The toolbar's zoom commands. */
    zoom: ZoomCommands;
}

export type RustDeskQuality = "best" | "balanced" | "low";

interface Props {
    start: RustDeskStart;
    /** RustDesk 的固定密碼；只交給核心。/ The permanent password, handed to the core only. */
    password: string;
    onConnected: (info: RustDeskPeerInfo) => void;
    onEnded: (failure: DesktopFailure | null) => void;
    onPeerInfo: (info: RustDeskPeerInfo) => void;
    onStats: (stats: StreamStats) => void;
    onRemoteClipboard: (text: string) => void;
    /** 要不要遠端的聲音（連線中也能切換）。/ Whether to receive the remote's sound (switchable while connected). */
    audio: boolean;
    /** 聲音的狀況變了。/ The sound's situation changed. */
    onSound?: (snapshot: SoundSnapshot) => void;
    /** 顯示偏好（縮放方式）。/ Display preferences (the scaling mode). */
    display: DisplayPrefs;
    /** 縮放狀態變了。/ The zoom changed. */
    onZoom?: (info: ZoomInfo) => void;
    /** 觸控裝置：手指當觸控板。/ Touch devices: the finger is a touchpad. */
    pointerMode?: boolean;
    /** 螢幕鍵盤開著沒。/ Whether the keyboard is up. */
    onKeyboard?: (shown: boolean) => void;
    /** 補充鍵列上 ⌘ / Win 那顆的字。/ The label of the ⌘ / Win key on the extra keys row. */
    metaLabel?: string;
}

type Globals = Partial<RustDeskCore> & {
    onGlobalEvent?: ((json: string) => void) | null;
    onRegisteredEvent?: ((json: string) => void) | null;
    onVideoFrame?: ((display: number, frame: VideoFrame) => boolean) | null;
    onRgba?: ((display: number, rgba: Uint8Array, width: number, height: number) => boolean) | null;
    onInitFinished?: (() => void) | null;
};

export const RustDeskViewer = forwardRef<RustDeskViewerHandle, Props>(function RustDeskViewer({ start, password, onConnected, onEnded, onPeerInfo, onStats, onRemoteClipboard, audio, onSound, display, onZoom, pointerMode = false, onKeyboard, metaLabel = "Win" }, ref) {
    const { t } = useI18n();
    const frameRef = useRef<HTMLDivElement | null>(null);
    const hostRef = useRef<HTMLDivElement | null>(null);
    const canvasRef = useRef<HTMLCanvasElement | null>(null);
    const rescaleRef = useRef<(() => void) | null>(null);
    const sinkRef = useRef<HTMLTextAreaElement | null>(null);
    const coreRef = useRef<RustDeskCore | null>(null);
    const scaleRef = useRef(1);
    const sizeRef = useRef({ width: 0, height: 0 });
    const infoRef = useRef<RustDeskPeerInfo | null>(null);
    const endedRef = useRef(false);
    const callbacks = useRef({ onConnected, onEnded, onPeerInfo, onStats, onRemoteClipboard, onSound });
    const soundRef = useRef(new SoundTap());
    const passwordRef = useRef(password);
    // 核心目前的 disable-audio 狀態（連線時設好；之後跟著 `audio` 切換）。/ The core's disable-audio state.
    const audioRef = useRef(audio);
    const appliedAudioRef = useRef<boolean | null>(null);
    useLayoutEffect(() => {
        callbacks.current = { onConnected, onEnded, onPeerInfo, onStats, onRemoteClipboard, onSound };
    });
    const [focused, setFocused] = useState(false);
    // 觸控裝置上的指標模式：兩指由 useDesktopPad 判斷。/ Pointer mode on a touch device decides two-finger gestures itself.
    const touch = useMediaQuery("(pointer: coarse)") ?? false;
    const padOn = touch && pointerMode;
    const padOnRef = useRef(padOn);
    useLayoutEffect(() => {
        padOnRef.current = padOn;
    });
    const zoom = useDesktopZoom(frameRef, () => rescaleRef.current?.(), () => !padOnRef.current, { mode: display.scale, percent: display.percent });
    const zoomApi = useRef({ pinch: zoom.pinch, reveal: zoom.reveal, last: zoom.last });
    const padSink = useRef<PadSink | null>(null);
    const pad = useDesktopPad(padOn, frameRef, hostRef, zoomApi, padSink);
    const padRef = useRef(pad);
    const barRef = useRef<HTMLDivElement | null>(null);
    const bottomPadRef = useRef(0);
    const keyboardUp = touch && focused;
    const inset = useKeyboardInset(keyboardUp, frameRef);
    const zoomRef = useRef({ layout: zoom.layout, restart: zoom.restart });
    const zoomCmds = useRef<ZoomCommands>(zoom);
    useLayoutEffect(() => {
        zoomRef.current = { layout: zoom.layout, restart: zoom.restart };
        zoomCmds.current = zoom;
        zoomApi.current = { pinch: zoom.pinch, reveal: zoom.reveal, last: zoom.last };
        padRef.current = pad;
    });
    const zoomInfo = zoom.info;
    useEffect(() => {
        onZoom?.(zoomInfo);
    }, [zoomInfo, onZoom]);

    const call = (name: string, arg?: unknown) => {
        const core = coreRef.current;
        if (!core) return;
        core.setByName(name, typeof arg === "string" || arg === undefined ? arg : JSON.stringify(arg));
    };

    // 補充鍵列：RustDesk 的修飾鍵是每個鍵附帶的旗標，所以修飾鍵本身不送。/ The extra keys row: RustDesk carries modifiers as flags on each key, so a modifier itself sends nothing.
    const keys = useDesktopKeys((key: DesktopKey, down: boolean) => {
        if (isMod(key)) return;
        const name = keyNameFor({ key, code: key, ctrlKey: false, altKey: false, metaKey: false });
        if (name) call("input_key", inputKeyJson(name, down, keysRef.current.flags()));
    });
    const keysRef = useRef(keys);
    useLayoutEffect(() => {
        keysRef.current = keys;
    });
    // 鍵盤與補充鍵列蓋住框的下面多少：畫面排在上面看得到的範圍。/ How much of the frame the keyboard and the keys row cover: the picture is laid out in what stays visible.
    useLayoutEffect(() => {
        const frame = frameRef.current;
        const pad = keyboardUp ? inset + (barRef.current?.offsetHeight ?? 0) : 0;
        if (!frame || pad === bottomPadRef.current) return;
        bottomPadRef.current = pad;
        frame.style.paddingBottom = pad ? `${pad}px` : "";
        rescaleRef.current?.();
    });
    const releaseKeys = keys.releaseAll;
    useEffect(() => {
        onKeyboard?.(focused);
        if (!focused) releaseKeys();
    }, [focused, onKeyboard, releaseKeys]);

    useImperativeHandle(ref, () => ({
        disconnect: () => call("session_close", ""),
        typeText: (text: string) => call("input_string", text),
        sendCtrlAltDel: () => call("ctrl_alt_del", ""),
        switchDisplay: (index: number) => call("switch_display", { value: index }),
        setQuality: (quality: RustDeskQuality) => call("image_quality", quality),
        focus: () => sinkRef.current?.focus(),
        toggleKeyboard: () => {
            const el = sinkRef.current;
            if (!el) return;
            if (document.activeElement === el) el.blur();
            else el.focus({ preventScroll: true });
        },
        resumeSound: () => soundRef.current.resume(),
        zoom: { zoomIn: () => zoomCmds.current.zoomIn(), zoomOut: () => zoomCmds.current.zoomOut(), setMode: (m) => zoomCmds.current.setMode(m), setPercent: (p) => zoomCmds.current.setPercent(p) },
    }), []);

    useEffect(() => {
        const frame = frameRef.current;
        const host = hostRef.current;
        const canvas = canvasRef.current;
        const sink = sinkRef.current;
        if (!frame || !host || !canvas || !sink) return;
        let disposed = false;
        endedRef.current = false;
        const clipboard = start.clipboard ?? "both";
        const ctx = canvas.getContext("2d");
        const coarse = window.matchMedia("(pointer: coarse)").matches;
        const cursors = new Map<string, { css: string; url: string; hotX: number; hotY: number }>();
        const end = (failure: DesktopFailure | null) => {
            if (endedRef.current) return;
            endedRef.current = true;
            callbacks.current.onEnded(failure);
        };

        // 比例由縮放模式決定（1:1 = 一個遠端像素一個 CSS px）；host 是裁切框，canvas 往左上挪平移量。
        // The scale comes from the zoom mode (1:1 = one remote pixel per CSS px); the host clips, the canvas shifts by the pan.
        const rescale = () => {
            const { width, height } = sizeRef.current;
            if (!width || !height) return;
            const whole = frame.getBoundingClientRect();
            const box = { width: whole.width, height: Math.max(40, whole.height - bottomPadRef.current) };
            const l = zoomRef.current.layout(box, { width, height }, 1);
            scaleRef.current = l.scale;
            host.style.width = `${l.hostWidth}px`;
            host.style.height = `${l.hostHeight}px`;
            canvas.style.width = `${width * l.scale}px`;
            canvas.style.height = `${height * l.scale}px`;
            canvas.style.marginLeft = `${-l.ox}px`;
            canvas.style.marginTop = `${-l.oy}px`;
            padRef.current.place();
        };
        rescaleRef.current = rescale;
        const observer = new ResizeObserver(rescale);
        observer.observe(frame);

        const draw = (display: number, width: number, height: number, paint: () => void) => {
            if (display !== (infoRef.current?.currentDisplay ?? 0)) return;
            if (canvas.width !== width || canvas.height !== height) {
                canvas.width = width;
                canvas.height = height;
                sizeRef.current = { width, height };
                // 換了螢幕或解析度：倍率回到預設。/ Another display or resolution: back to the default zoom.
                zoomRef.current.restart();
                rescale();
            }
            paint();
        };

        const g = window as unknown as Globals;
        const install = () => {
            g.onGlobalEvent = (json: string) => {
                let e: Record<string, unknown>;
                try {
                    e = JSON.parse(json);
                } catch {
                    return;
                }
                const name = String(e.name ?? "");
                switch (name) {
                    case "peer_info":
                    case "sync_peer_info": {
                        const first = !infoRef.current;
                        const info = parsePeerInfo(e, infoRef.current);
                        infoRef.current = info;
                        callbacks.current.onPeerInfo(info);
                        if (first) {
                            callbacks.current.onConnected(info);
                            // 觸控裝置：焦點 = 鍵盤，不自己叫出來。/ Touch devices: focus means the keyboard, so it is not taken here.
                            if (!coarse) sink.focus();
                        }
                        break;
                    }
                    case "switch_display": {
                        if (infoRef.current) {
                            const d = Number(e.display);
                            if (Number.isFinite(d)) infoRef.current = { ...infoRef.current, currentDisplay: d };
                            callbacks.current.onPeerInfo(infoRef.current);
                        }
                        break;
                    }
                    case "update_quality_status":
                        callbacks.current.onStats(qualityToStats(e, infoRef.current?.currentDisplay ?? 0));
                        break;
                    case "msgbox": {
                        const m = { type: String(e.type ?? ""), title: String(e.title ?? ""), text: String(e.text ?? "") };
                        const socket = m.type === "error" ? rustdeskSocketFailure(m.text, infoRef.current !== null) : undefined;
                        if (socket !== undefined) {
                            end(socket);
                            break;
                        }
                        const action = classifyMsgbox(m);
                        // 核心先發 msgbox 事件、之後才記下等答案的 resolver，所以同步回答會被丟掉：下一個 tick 再答。
                        // The core emits the msgbox before it stores the resolver, so a synchronous answer is lost: answer next tick.
                        if (action.kind === "continue") setTimeout(() => call("common", { name: "continue-insecure-connection", value: "Y" }), 0);
                        else if (action.kind === "failure") {
                            end(action.failure);
                            setTimeout(() => call("session_close", ""), 0);
                        }
                        break;
                    }
                    case "cursor_data": {
                        const id = String(e.id ?? "");
                        const width = Number(e.width);
                        const height = Number(e.height);
                        try {
                            const colors = JSON.parse(String(e.colors ?? "[]")) as number[];
                            if (width > 0 && height > 0 && colors.length >= width * height * 4) {
                                const c = document.createElement("canvas");
                                c.width = width;
                                c.height = height;
                                const cx = c.getContext("2d");
                                if (cx) {
                                    cx.putImageData(new ImageData(new Uint8ClampedArray(colors.slice(0, width * height * 4)), width, height), 0, 0);
                                    const url = c.toDataURL();
                                    const hotX = Number(e.hotx) || 0;
                                    const hotY = Number(e.hoty) || 0;
                                    cursors.set(id, { css: `url(${url}) ${hotX} ${hotY}, auto`, url, hotX, hotY });
                                    canvas.style.cursor = cursors.get(id)?.css ?? "auto";
                                    if (coarse) padRef.current.setImage({ url, hotX, hotY });
                                }
                            }
                        } catch {
                            // 游標資料壞了就用預設游標。/ Bad cursor data: keep the default cursor.
                        }
                        break;
                    }
                    case "cursor_id": {
                        const cur = cursors.get(String(e.id ?? ""));
                        if (cur) {
                            canvas.style.cursor = cur.css;
                            if (coarse) padRef.current.setImage(cur);
                        }
                        break;
                    }
                    case "clipboard": {
                        // 只有雙向時才收遠端複製的文字（to_remote = 只能貼進去）。/ Remote text only comes back when the direction is both.
                        const text = typeof e.content === "string" ? e.content : typeof e.text === "string" ? e.text : "";
                        if (text && clipboard === "both") callbacks.current.onRemoteClipboard(text);
                        break;
                    }
                    default:
                        break;
                }
            };
            g.onVideoFrame = (display: number, frame: VideoFrame) => {
                try {
                    draw(display, frame.displayWidth, frame.displayHeight, () => ctx?.drawImage(frame, 0, 0));
                } finally {
                    frame.close();
                }
                return true;
            };
            g.onRgba = (display: number, rgba: Uint8Array, width: number, height: number) => {
                if (width > 0 && height > 0) {
                    draw(display, width, height, () => ctx?.putImageData(new ImageData(new Uint8ClampedArray(rgba), width, height), 0, 0));
                }
                return true;
            };
        };

        // 滑鼠：座標除以縮放比例 = 遠端像素。/ Mouse: client coordinates ÷ scale = remote pixels.
        const remotePoint = (ev: MouseEvent) => {
            const r = canvas.getBoundingClientRect();
            const s = scaleRef.current || 1;
            return { x: (ev.clientX - r.left) / s, y: (ev.clientY - r.top) / s };
        };
        const onMouseMove = (ev: MouseEvent) => {
            const p = remotePoint(ev);
            call("send_mouse", mouseJson("", p.x, p.y, null, ev));
        };
        const onMouseDown = (ev: MouseEvent) => {
            ev.preventDefault();
            if (!coarse) sink.focus();
            const p = remotePoint(ev);
            call("send_mouse", mouseJson("down", p.x, p.y, mouseButtonName(ev.button), ev));
        };
        const onMouseUp = (ev: MouseEvent) => {
            ev.preventDefault();
            const p = remotePoint(ev);
            call("send_mouse", mouseJson("up", p.x, p.y, mouseButtonName(ev.button), ev));
        };
        const onWheel = (ev: WheelEvent) => {
            ev.preventDefault();
            const steps = wheelSteps(ev.deltaX, ev.deltaY);
            if (!steps.x && !steps.y) return;
            const p = remotePoint(ev);
            const m = mouseJson("wheel", p.x, p.y, null, ev);
            // 滾輪用 x / y 表示格數（不是座標）。/ For wheel events x / y carry the steps.
            m.x = String(steps.x);
            m.y = String(steps.y);
            call("send_mouse", m);
        };
        const onContextMenu = (ev: MouseEvent) => ev.preventDefault();
        // 指標模式：座標已經是遠端像素；修飾鍵跟著補充鍵列（Ctrl + 點擊）。滾輪一次一格。
        // Pointer mode: positions are remote px already; modifiers follow the extra keys row (Ctrl + click). The wheel goes one step at a time.
        padSink.current = {
            move: (p) => call("send_mouse", mouseJson("", p.x, p.y, null, keysRef.current.flags())),
            button: (p, button, down) => {
                call("send_mouse", mouseJson(down ? "down" : "up", p.x, p.y, button, keysRef.current.flags()));
                // Ctrl + 點擊也算用掉只套用一次的修飾鍵。/ A Ctrl + click uses up a one-shot modifier too.
                if (!down) keysRef.current.typed();
            },
            wheel: (p, x, y) => {
                const one = (sx: number, sy: number) => {
                    const m = mouseJson("wheel", p.x, p.y, null, keysRef.current.flags());
                    m.x = String(sx);
                    m.y = String(sy);
                    call("send_mouse", m);
                };
                for (let i = 0; i < Math.abs(y); i++) one(0, Math.sign(y));
                for (let i = 0; i < Math.abs(x); i++) one(Math.sign(x), 0);
            },
        };
        canvas.addEventListener("mousemove", onMouseMove);
        canvas.addEventListener("mousedown", onMouseDown);
        canvas.addEventListener("mouseup", onMouseUp);
        canvas.addEventListener("wheel", onWheel, { passive: false });
        canvas.addEventListener("contextmenu", onContextMenu);

        // 鍵盤：組字中不送按鍵；組好的字一次送。/ Keys go out as legacy names; composed text as one string.
        // 補充鍵列上按著的修飾鍵併進每個鍵的旗標。/ Modifiers held on the extra keys row join each key's flags.
        const withBar = (ev: KeyboardEvent) => {
            const f = keysRef.current.flags();
            return { altKey: ev.altKey || f.altKey, ctrlKey: ev.ctrlKey || f.ctrlKey, shiftKey: ev.shiftKey || f.shiftKey, metaKey: ev.metaKey || f.metaKey };
        };
        const isModifierEvent = (ev: KeyboardEvent) => ev.key === "Control" || ev.key === "Alt" || ev.key === "Shift" || ev.key === "Meta";
        const onKeyDown = (ev: KeyboardEvent) => {
            const mods = withBar(ev);
            const name = keyNameFor({ key: ev.key, code: ev.code, ctrlKey: mods.ctrlKey, altKey: mods.altKey, metaKey: mods.metaKey, isComposing: ev.isComposing, keyCode: ev.keyCode });
            if (!name) return;
            ev.preventDefault();
            call("input_key", inputKeyJson(name, true, mods));
        };
        const onKeyUp = (ev: KeyboardEvent) => {
            const mods = withBar(ev);
            const name = keyNameFor({ key: ev.key, code: ev.code, ctrlKey: mods.ctrlKey, altKey: mods.altKey, metaKey: mods.metaKey, isComposing: ev.isComposing, keyCode: ev.keyCode });
            if (!name) return;
            ev.preventDefault();
            call("input_key", inputKeyJson(name, false, mods));
            // 只套用一次的修飾鍵：這個鍵打完就放開。/ One-shot modifiers let go after this key.
            if (!isModifierEvent(ev)) keysRef.current.typed();
        };
        const onComposition = (ev: CompositionEvent) => {
            if (ev.data) call("input_string", ev.data);
            sink.value = "";
        };
        const onInput = (ev: Event) => {
            const ie = ev as InputEvent;
            if (ie.isComposing) return;
            // 沒經 keydown 的輸入（手機鍵盤、語音）：keydown 送出去的鍵都擋掉了預設行為，不會走到這裡，所以到這裡的都還沒送。
            // 補充鍵列按著修飾鍵時，單一個字當成按鍵送（Ctrl + c），其餘整段送。
            // Input that bypassed keydown (mobile keyboards, dictation): a key sent from keydown had its default
            // cancelled and never gets here, so whatever arrives was not sent yet. With a modifier held on the extra
            // keys row a single character goes as a key (Ctrl + c); anything else as text.
            if (ie.inputType === "insertText" && ie.data) {
                const f = keysRef.current.flags();
                if (Array.from(ie.data).length === 1 && (f.ctrlKey || f.altKey || f.metaKey)) {
                    call("input_key", inputKeyJson(ie.data.toLowerCase(), true, f));
                    call("input_key", inputKeyJson(ie.data.toLowerCase(), false, f));
                } else {
                    call("input_string", ie.data);
                }
                keysRef.current.typed();
            }
            sink.value = "";
        };
        const onFocus = () => setFocused(true);
        const [onBlur, cancelBlur] = settledBlur(() => document.activeElement === sink, () => setFocused(false));
        sink.addEventListener("keydown", onKeyDown);
        // 聲音的聽診器：核心建 AudioContext / AudioDecoder 時經過這裡。/ The sound tap the core's audio passes through.
        const tap = soundRef.current;
        tap.reset();
        const untap = installRustDeskTap(tap);
        let lastSnapshot: SoundSnapshot = EMPTY_SNAPSHOT;
        const soundTimer = setInterval(() => {
            const snap = tap.snapshot();
            if (!sameSnapshot(snap, lastSnapshot)) {
                lastSnapshot = snap;
                callbacks.current.onSound?.(snap);
            }
        }, 500);
        sink.addEventListener("keyup", onKeyUp);
        sink.addEventListener("compositionend", onComposition);
        sink.addEventListener("input", onInput);
        sink.addEventListener("focus", onFocus);
        sink.addEventListener("blur", onBlur);

        void loadRustDeskCore()
            .then(async (core) => {
                if (disposed) return;
                coreRef.current = core;
                install();
                if (!core.rdCore?.ready) {
                    await new Promise<void>((resolve) => {
                        g.onInitFinished = () => resolve();
                        core.init();
                    });
                }
                if (disposed) return;
                const url = rustdeskWsUrl(getWsOrigin(), start);
                call("option", { name: "custom-rendezvous-server", value: url });
                call("option", { name: "relay-server", value: url });
                call("option", { name: "key", value: "" });
                // 剪貼簿關掉 = 這台的 disable-clipboard：核心不再送本機的剪貼簿，登入時也請裝置別送它的。
                // Clipboard off = the peer's disable-clipboard: the core stops sending ours and asks the device not to send its own.
                call("option:peer", { id: peerIdFor(start), name: "disable-clipboard", value: clipboard === "off" ? "Y" : "N" });
                // 聲音關掉 = disable-audio：登入時就請裝置別送（省頻寬），不只是靜音。/ Sound off asks the device not to send it at all.
                call("option:peer", { id: peerIdFor(start), name: "disable-audio", value: audioRef.current ? "N" : "Y" });
                appliedAudioRef.current = audioRef.current;
                call("session_add_sync", { id: peerIdFor(start), password: passwordRef.current, isFileTransfer: false, isTerminal: false });
                call("session_start", { id: peerIdFor(start) });
            })
            .catch(() => end({ key: "desktop.err.rdCore", at: "browser" }));

        return () => {
            disposed = true;
            clearInterval(soundTimer);
            rescaleRef.current = null;
            padSink.current = null;
            observer.disconnect();
            canvas.removeEventListener("mousemove", onMouseMove);
            canvas.removeEventListener("mousedown", onMouseDown);
            canvas.removeEventListener("mouseup", onMouseUp);
            canvas.removeEventListener("wheel", onWheel);
            canvas.removeEventListener("contextmenu", onContextMenu);
            sink.removeEventListener("keydown", onKeyDown);
            sink.removeEventListener("keyup", onKeyUp);
            sink.removeEventListener("compositionend", onComposition);
            sink.removeEventListener("input", onInput);
            sink.removeEventListener("focus", onFocus);
            sink.removeEventListener("blur", onBlur);
            cancelBlur();
            if (coreRef.current) {
                try {
                    coreRef.current.setByName("session_close", "");
                } catch {
                    // 已經關了。/ Already closed.
                }
            }
            g.onGlobalEvent = null;
            g.onVideoFrame = null;
            g.onRgba = null;
            coreRef.current = null;
            infoRef.current = null;
            appliedAudioRef.current = null;
            untap();
        };
    }, [start]);

    // 連線中切換聲音：核心的 option:toggle 會翻轉 disable-audio、送給裝置並（取消）靜音。
    // Switching sound while connected: option:toggle flips disable-audio, tells the device and (un)mutes.
    useEffect(() => {
        audioRef.current = audio;
        const applied = appliedAudioRef.current;
        if (applied === null || applied === audio || !coreRef.current) return;
        call("option:toggle", "disable-audio");
        appliedAudioRef.current = audio;
    }, [audio]);

    return (
        <div
            ref={frameRef}
            className="relative flex h-full w-full touch-none items-center justify-center overflow-hidden bg-black"
            aria-label={t("desktop.viewerLabel")}
            // 觸控裝置上點畫面不拿焦點（那會叫出鍵盤）。/ On touch devices a press on the picture takes no focus (that would bring up the keyboard).
            onMouseDown={(e) => { if (!touch) keepTypingFocus(e, () => sinkRef.current?.focus()); }}
        >
            <div ref={hostRef} className="relative shrink-0 overflow-hidden">
                <canvas ref={canvasRef} className="block max-w-none" width={0} height={0} />
            </div>
            {zoom.touch && <ZoomControl zoom={zoom} pointer={padOn} />}
            {keyboardUp && (
                <DesktopKeyBar ref={barRef} keys={keys} metaLabel={metaLabel} onClose={() => sinkRef.current?.blur()} className="absolute inset-x-0 z-[6]" style={{ bottom: inset }} />
            )}
            <textarea
                ref={sinkRef}
                aria-hidden="true"
                tabIndex={-1}
                autoComplete="off"
                autoCapitalize="off"
                autoCorrect="off"
                spellCheck={false}
                // 觸控裝置上釘在視窗頂端：鍵盤彈起時一定看得到，瀏覽器不必為了露出它捲動頁面。/ Pinned to the window's top on touch devices: always visible when a keyboard opens, so the browser never scrolls the page to reveal it.
                className={cn("h-0 w-0 resize-none border-0 bg-transparent p-0 text-transparent opacity-0 outline-none", touch ? "fixed left-0 top-0" : "absolute bottom-0 left-0")}
            />
            {!focused && !touch && (
                <div className="pointer-events-none absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-1.5 rounded-md bg-foreground px-3 py-1.5 text-sm font-medium text-background shadow-pop">
                    <MousePointerClick size={14} aria-hidden /> {t("desktop.clickToType")}
                </div>
            )}
        </div>
    );
});
