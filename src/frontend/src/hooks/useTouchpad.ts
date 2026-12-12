"use client";

/**
 * 遠端畫面的「指標模式」（手機觸控板）：在 noVNC 之前攔下原始觸控事件（noVNC 完全收不到），用 `lib/touchpad.ts` 的
 * 狀態機判斷手勢，再用 RFB 自己的滑鼠函式送出；游標用 noVNC 自己畫的（遠端的形狀：箭頭、I 字、手指），由我們決定位置。
 * Pointer mode for the remote screen (a touchpad on phones): raw touch events are caught before noVNC (which never sees
 * them), the state machine in `lib/touchpad.ts` decides the gesture, and RFB's own mouse functions send it; the cursor is
 * noVNC's own (the remote's shape: arrow, I-beam, hand), placed where the touchpad says.
 * 畫面是固定解析度、在瀏覽器裡縮放時（`zoomRef` 有值）：兩指捏合 = 縮放這邊的畫面（一起滑還是滾輪），游標跑出看得到的
 * 範圍時畫面跟過去。觸控模式在那種畫面上的兩指手勢是下面的 `useFixedTouch`。
 * With a fixed-size picture zoomed in the browser (`zoomRef` set): a two-finger pinch zooms the picture here (sliding
 * together is still the wheel) and the view follows the cursor. Touch mode's two-finger gestures on such a picture
 * are `useFixedTouch` below.
 */
import { useEffect, type RefObject } from "react";
import { HOLD_MS, moveCursor, PAD_IDLE, padStep, SCROLL_PX, twoFingerKind, type PadAction, type PadEvent, type PadState, type Point, type TwoFingerKind } from "@/lib/touchpad";
import type { DesktopZoom } from "@/hooks/useDesktopZoom";

/** 固定解析度畫面的縮放（沒有 = 遠端跟著視窗，不在這邊縮放）。/ The zoom of a fixed-size picture (null = the remote follows the window; nothing is zoomed here). */
export type ZoomApi = Pick<DesktopZoom, "pinch" | "reveal" | "panBy">;

/** RFB 內部的滑鼠函式（vendored KasmVNC fork，見 vendor/kasm-novnc）。/ RFB's internal mouse functions (the vendored fork). */
interface MouseRfb {
    _canvas?: HTMLCanvasElement;
    _cursor?: { move(clientX: number, clientY: number): void };
    _handleMouseMove(x: number, y: number): void;
    _handleMouseButton(x: number, y: number, down: boolean, bmask: number): void;
    /** noVNC 的手勢判斷（觸控模式）。/ noVNC's gesture handler (touch mode). */
    _gestures?: {
        _state: number;
        _tracked: unknown[];
        _ignored: unknown[];
        _waitingRelease: boolean;
        _hasDetectedGesture(): boolean;
        _stopLongpressTimeout(): void;
        _stopTwoTouchTimeout(): void;
    };
}

/** gesturehandler.js 的 GH_INITSTATE：還沒排除任何手勢。/ gesturehandler.js's GH_INITSTATE: no gesture ruled out yet. */
const GH_INITSTATE = 127;

const spread = (t: TouchList) => (t.length >= 2 ? Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY) : 0);

const LEFT = 0x1, RIGHT = 0x4, WHEEL_UP = 0x8, WHEEL_DOWN = 0x10, WHEEL_LEFT = 0x20, WHEEL_RIGHT = 0x40;

function centre(list: TouchList): Point {
    let x = 0, y = 0;
    for (let i = 0; i < list.length; i++) { x += list[i].clientX; y += list[i].clientY; }
    return list.length ? { x: x / list.length, y: y / list.length } : { x: 0, y: 0 };
}

export function useTouchpad(
    enabled: boolean,
    screenRef: RefObject<HTMLElement | null>,
    rfbRef: RefObject<unknown>,
    /** 游標目前的位置（相對於畫面元素頂端，鍵盤彈起時用來決定推多少）。/ The cursor's spot from the screen's top (for the keyboard push). */
    pointYRef: RefObject<number | null>,
    /** 固定解析度時的縮放（`current` 是 null = 跟著視窗）。/ The zoom while the size is fixed (`current` null = following the window). */
    zoomRef?: RefObject<ZoomApi | null>,
    /** 排版變了（縮放、平移）要重新放游標：掛上後 `current` 就是那個函式。/ Re-place the cursor after a layout change: `current` is that function while mounted. */
    placeRef?: RefObject<(() => void) | null>,
) {
    useEffect(() => {
        const screen = screenRef.current;
        if (!enabled || !screen) return;
        const rfb = () => rfbRef.current as MouseRfb | null;
        const canvas = () => rfb()?._canvas ?? null;
        const sizeOf = (c: HTMLCanvasElement) => { const r = c.getBoundingClientRect(); return { width: r.width, height: r.height }; };
        // 游標位置記成畫面的比例（0–1）：canvas 縮放、轉向時位置跟著走。/ The cursor as fractions of the screen (0–1), so it follows rescaling and rotation.
        let frac = { x: 0.5, y: 0.5 };
        let state: PadState = PAD_IDLE;
        let holdTimer: ReturnType<typeof setTimeout> | undefined;
        // 兩指（只在畫面可以縮放時判斷捏合）；捏合結束後手指全部離開前的觸控都不算。
        // Two fingers (a pinch is only looked for while the picture can be zoomed); after one, touches are ignored until every finger is up.
        let pair: { centre: Point; distance: number; kind: TwoFingerKind | null } | null = null;
        let spent = false;
        const inScreen = (p: Point): Point => { const r = screen.getBoundingClientRect(); return { x: p.x - r.left, y: p.y - r.top }; };

        const posPx = (c: HTMLCanvasElement): Point => { const z = sizeOf(c); return { x: frac.x * z.width, y: frac.y * z.height }; };
        const place = () => {
            const c = canvas();
            if (!c) return;
            const p = posPx(c);
            const cr = c.getBoundingClientRect(), sr = screen.getBoundingClientRect();
            rfb()?._cursor?.move(cr.left + p.x, cr.top + p.y);
            pointYRef.current = cr.top - sr.top + p.y;
        };
        const act = (a: PadAction) => {
            const r = rfb(), c = canvas();
            if (!r || !c) return;
            let p = posPx(c);
            switch (a.kind) {
                case "move": {
                    const z = sizeOf(c);
                    p = moveCursor(p, a.dx, a.dy, z);
                    frac = { x: z.width ? p.x / z.width : 0.5, y: z.height ? p.y / z.height : 0.5 };
                    r._handleMouseMove(p.x, p.y);
                    // 固定解析度：游標跑出看得到的範圍，畫面跟過去（canvas 的像素大小 = 遠端的大小）。
                    // Fixed size: the view follows a cursor that left the visible part (the canvas's pixel size is the remote's).
                    zoomRef?.current?.reveal({ x: frac.x * c.width, y: frac.y * c.height });
                    break;
                }
                case "click": {
                    const b = a.button === "right" ? RIGHT : LEFT;
                    r._handleMouseMove(p.x, p.y);
                    r._handleMouseButton(p.x, p.y, true, b);
                    r._handleMouseButton(p.x, p.y, false, b);
                    break;
                }
                case "down": r._handleMouseMove(p.x, p.y); r._handleMouseButton(p.x, p.y, true, LEFT); break;
                case "up": r._handleMouseButton(p.x, p.y, false, LEFT); break;
                case "scroll": {
                    // 內容跟著手指走：手指往下 = 滾輪往上。/ Content follows the fingers: fingers down = wheel up.
                    const press = (n: number, pos: number, neg: number) => {
                        const b = n > 0 ? pos : neg;
                        for (let i = 0; i < Math.abs(n); i++) { r._handleMouseButton(p.x, p.y, true, b); r._handleMouseButton(p.x, p.y, false, b); }
                    };
                    press(a.y, WHEEL_UP, WHEEL_DOWN);
                    press(a.x, WHEEL_LEFT, WHEEL_RIGHT);
                    break;
                }
            }
        };
        const feed = (e: PadEvent) => {
            const r = padStep(state, e);
            state = r.state;
            r.actions.forEach(act);
            place();
        };
        const onTouch = (e: TouchEvent) => {
            // noVNC（canvas 上的手勢與聚焦）收不到，頁面也不捲動。/ noVNC (gestures and focus on the canvas) never sees it; the page doesn't scroll.
            e.stopPropagation();
            if (e.cancelable) e.preventDefault();
            const t = performance.now();
            const fingers = e.touches.length;
            const at = fingers ? centre(e.touches) : centre(e.changedTouches);
            const zoom = zoomRef?.current ?? null;
            if (spent) {
                if (fingers === 0) spent = false;
                return;
            }
            if (e.type === "touchstart") {
                if (fingers === 2 && zoom) pair = { centre: at, distance: spread(e.touches), kind: null };
                feed({ type: "start", at, fingers, t });
                clearTimeout(holdTimer);
                if (fingers === 1) holdTimer = setTimeout(() => feed({ type: "hold", t: performance.now() }), HOLD_MS);
            } else if (e.type === "touchmove") {
                if (fingers === 2 && pair && zoom) {
                    if (pair.kind === null) {
                        pair.kind = twoFingerKind(pair, { centre: at, distance: spread(e.touches) });
                        if (pair.kind === "pinch") {
                            // 捏合：交給縮放，觸控板這邊的手勢作廢（不會變成右鍵）。/ A pinch goes to the zoom; the pad's own gesture is dropped (no right-click).
                            state = PAD_IDLE;
                            zoom.pinch.begin(inScreen(pair.centre), pair.distance);
                        }
                    }
                    if (pair.kind === "pinch") {
                        zoom.pinch.move(inScreen(at), spread(e.touches));
                        return;
                    }
                    if (pair.kind === null) return;
                }
                const before = state.phase;
                feed({ type: "move", at, fingers, t });
                if (state.phase !== before) clearTimeout(holdTimer);
            } else {
                clearTimeout(holdTimer);
                if (pair?.kind === "pinch") {
                    zoom?.pinch.end();
                    pair = null;
                    spent = fingers > 0;
                    return;
                }
                if (fingers === 0) pair = null;
                feed({ type: "end", at, fingers, t });
            }
        };
        const types = ["touchstart", "touchmove", "touchend", "touchcancel"] as const;
        for (const ty of types) screen.addEventListener(ty, onTouch, { capture: true, passive: false });
        const ro = new ResizeObserver(place);
        ro.observe(screen);
        place();
        if (placeRef) placeRef.current = place;
        return () => {
            if (placeRef) placeRef.current = null;
            for (const ty of types) screen.removeEventListener(ty, onTouch, { capture: true });
            clearTimeout(holdTimer);
            ro.disconnect();
            pointYRef.current = null;
        };
    }, [enabled, screenRef, rfbRef, pointYRef, zoomRef, placeRef]);
}

/**
 * 觸控模式（點哪裡按哪裡，noVNC 自己處理）碰上固定解析度的畫面：兩指交給這邊 —— 捏合 = 縮放這邊的畫面；一起滑 = 先捲這邊的
 * 畫面，捲到邊了剩下的才是遠端的滾輪（和巢狀捲動一樣）。單指完全不碰，照舊是 noVNC 的點擊 / 拖曳 / 長按。
 * 第二根手指落下時 noVNC 還在等第一根手指的結果（點擊？長按？），這裡把它的手勢狀態歸零（不然計時器到了會補一個長按），
 * 之後到手指全部離開前它都收不到事件；它已經認定是拖曳（按鍵已經按下）的話就不接手。
 * Touch mode (taps press where they land; noVNC handles them) on a fixed-size picture: two fingers are handled here.
 * A pinch zooms the picture; sliding together pans it first and only what is left at its edge becomes the remote's
 * wheel, like nested scrolling. One finger is untouched: noVNC's own tap / drag / long-press. When the second finger
 * lands noVNC is still waiting on the first (a tap? a long-press?), so its gesture state is reset (or its timer would
 * add a long-press) and it sees nothing until every finger is up; if it already decided on a drag (button down),
 * nothing is taken over.
 */
export function useFixedTouch(enabled: boolean, screenRef: RefObject<HTMLElement | null>, rfbRef: RefObject<unknown>, zoomRef: RefObject<ZoomApi | null>) {
    useEffect(() => {
        const screen = screenRef.current;
        if (!enabled || !screen) return;
        const rfb = () => rfbRef.current as MouseRfb | null;
        let own = false;
        let pair: { centre: Point; distance: number; kind: TwoFingerKind | null } | null = null;
        let last: Point = { x: 0, y: 0 };
        let acc: Point = { x: 0, y: 0 };
        const inScreen = (p: Point): Point => { const r = screen.getBoundingClientRect(); return { x: p.x - r.left, y: p.y - r.top }; };
        const wheel = (at: Point, x: number, y: number) => {
            const r = rfb(), c = r?._canvas;
            if (!r || !c) return;
            const cr = c.getBoundingClientRect();
            const p = { x: at.x - cr.left, y: at.y - cr.top };
            const press = (n: number, pos: number, neg: number) => {
                const b = n > 0 ? pos : neg;
                for (let i = 0; i < Math.abs(n); i++) { r._handleMouseButton(p.x, p.y, true, b); r._handleMouseButton(p.x, p.y, false, b); }
            };
            // 內容跟著手指走：手指往下 = 滾輪往上。/ Content follows the fingers: fingers down = wheel up.
            press(y, WHEEL_UP, WHEEL_DOWN);
            press(x, WHEEL_LEFT, WHEEL_RIGHT);
        };
        const onTouch = (e: TouchEvent) => {
            const zoom = zoomRef.current;
            if (!zoom) return;
            const fingers = e.touches.length;
            const at = fingers ? centre(e.touches) : centre(e.changedTouches);
            if (!own) {
                if (e.type !== "touchstart" || fingers < 2) return;
                const g = rfb()?._gestures;
                if (g?._hasDetectedGesture()) return;
                if (g) {
                    g._stopLongpressTimeout();
                    g._stopTwoTouchTimeout();
                    g._tracked = [];
                    g._ignored = [];
                    g._waitingRelease = false;
                    g._state = GH_INITSTATE;
                }
                own = true;
                pair = { centre: at, distance: spread(e.touches), kind: null };
                last = at;
                acc = { x: 0, y: 0 };
            }
            e.stopPropagation();
            if (e.cancelable) e.preventDefault();
            if (e.type === "touchmove" && fingers >= 2 && pair) {
                if (pair.kind === null) {
                    pair.kind = twoFingerKind(pair, { centre: at, distance: spread(e.touches) });
                    if (pair.kind === "pinch") zoom.pinch.begin(inScreen(pair.centre), pair.distance);
                    last = at;
                }
                if (pair.kind === "pinch") zoom.pinch.move(inScreen(at), spread(e.touches));
                else if (pair.kind === "slide") {
                    // 手指往右 = 內容跟著往右 = 往左捲；捲不動的部分累積成滾輪格數。/ Fingers right = content right = pan left; what cannot pan adds up to wheel steps.
                    const rest = zoom.panBy(-(at.x - last.x), -(at.y - last.y));
                    acc = { x: acc.x - rest.x, y: acc.y - rest.y };
                    const sx = Math.trunc(acc.x / SCROLL_PX), sy = Math.trunc(acc.y / SCROLL_PX);
                    if (sx || sy) {
                        acc = { x: acc.x - sx * SCROLL_PX, y: acc.y - sy * SCROLL_PX };
                        wheel(at, sx, sy);
                    }
                    last = at;
                }
            } else if (e.type === "touchend" || e.type === "touchcancel") {
                if (fingers < 2 && pair?.kind === "pinch") {
                    zoom.pinch.end();
                    pair = null;
                }
                if (fingers === 0) {
                    own = false;
                    pair = null;
                }
            } else if (fingers >= 2) {
                last = at;
            }
        };
        const types = ["touchstart", "touchmove", "touchend", "touchcancel"] as const;
        for (const ty of types) screen.addEventListener(ty, onTouch, { capture: true, passive: false });
        return () => {
            for (const ty of types) screen.removeEventListener(ty, onTouch, { capture: true });
        };
    }, [enabled, screenRef, rfbRef, zoomRef]);
}
