"use client";

/**
 * 遠端桌面的「指標模式」（手機觸控板；guacd 與 RustDesk 兩個畫面共用，遠端瀏覽器的那個在 useTouchpad）：
 * 手指不是直接點在畫面上，而是像筆電觸控板一樣移動遠端的游標 —— 單指滑動移游標、輕點 = 在游標位置點一下、
 * 按住再拖 = 拖曳、雙指輕點 = 右鍵、雙指一起滑 = 滾輪、雙指捏合 = 縮放這邊的畫面。手勢判斷是 lib/touchpad.ts 的
 * 純狀態機（和遠端瀏覽器同一個），這裡只負責：在畫面元件自己的觸控處理之前攔下事件、把游標位置記成遠端像素、
 * 畫出游標、游標跑到看不到的地方時叫縮放模組把畫面捲過去。
 * Pointer mode for the remote desktop (a touchpad on phones; shared by the guacd and RustDesk viewers — the remote
 * browser's is useTouchpad): the finger moves the remote cursor like a laptop touchpad instead of pressing where it
 * lands. One finger moves the cursor, a tap clicks at the cursor, hold then drag drags, a two-finger tap
 * right-clicks, two fingers sliding together turn the wheel, a pinch zooms the picture here. The gesture logic is
 * the pure state machine in lib/touchpad.ts (the remote browser's); this hook catches the touches before the
 * viewer's own handling, keeps the cursor in remote pixels, draws it and asks the zoom module to follow it.
 */
import { useCallback, useEffect, useRef, type RefObject } from "react";
import { HOLD_MS, moveCursor, PAD_IDLE, padStep, twoFingerKind, type PadAction, type PadEvent, type PadState, type Point, type TwoFingerKind } from "@/lib/touchpad";
import type { DesktopZoom } from "@/hooks/useDesktopZoom";

/** 畫面元件怎麼把滑鼠送到遠端；座標是內容（目前顯示的那一塊）的遠端像素。/ How a viewer sends the mouse; coordinates are remote px of the shown content. */
export interface PadSink {
    move: (p: Point) => void;
    button: (p: Point, button: "left" | "right", down: boolean) => void;
    /** 滾輪格數：y > 0 = 內容往下（滾輪往上）。/ Wheel steps: y > 0 moves the content down (wheel up). */
    wheel: (p: Point, x: number, y: number) => void;
}

/** 遠端還沒給游標圖時用的箭頭。/ The arrow used until the remote sends its cursor image. */
const ARROW = `url("data:image/svg+xml,${encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="20" height="24" viewBox="0 0 20 24"><path d="M2 1.5v18l4.6-4.4 3 7 2.9-1.3-3-6.8H16z" fill="#111" stroke="#fff" stroke-width="1.6" stroke-linejoin="round"/></svg>')}")`;

interface CursorImage {
    url: string;
    hotX: number;
    hotY: number;
}

function centre(list: TouchList): Point {
    let x = 0, y = 0;
    for (let i = 0; i < list.length; i++) { x += list[i].clientX; y += list[i].clientY; }
    return list.length ? { x: x / list.length, y: y / list.length } : { x: 0, y: 0 };
}

export interface DesktopPad {
    /** 排版變了（縮放、平移、裁切）：把游標放回它在畫面上的位置。/ The layout changed: put the cursor back where it belongs. */
    place: () => void;
    /** 遠端換了游標的圖（null = 用預設箭頭）。/ The remote changed its cursor image (null = the default arrow). */
    setImage: (image: CursorImage | null) => void;
}

export function useDesktopPad(
    enabled: boolean,
    frameRef: RefObject<HTMLElement | null>,
    /** 裁切框（游標畫在裡面，超出就被裁掉）。/ The clip box the cursor is drawn in. */
    hostRef: RefObject<HTMLElement | null>,
    zoomRef: RefObject<Pick<DesktopZoom, "pinch" | "reveal" | "last">>,
    sink: RefObject<PadSink | null>,
): DesktopPad {
    const cursorRef = useRef<HTMLDivElement | null>(null);
    // 游標位置（遠端像素，相對內容左上）；null = 還沒有畫面，第一次用時放在中央。/ The cursor in remote px; null until there is a picture, then the centre.
    const posRef = useRef<Point | null>(null);
    const imageRef = useRef<CursorImage | null>(null);
    const enabledRef = useRef(enabled);

    const paint = useCallback(() => {
        const el = cursorRef.current;
        if (!el) return;
        const img = imageRef.current;
        el.style.backgroundImage = img ? `url("${img.url}")` : ARROW;
        el.dataset.hot = img ? `${img.hotX},${img.hotY}` : "2,1";
    }, []);

    const place = useCallback(() => {
        const el = cursorRef.current;
        const l = zoomRef.current?.last();
        if (!el) return;
        if (!enabledRef.current || !l || l.content.width <= 0) {
            el.style.display = "none";
            return;
        }
        if (!posRef.current) posRef.current = { x: l.content.width / 2, y: l.content.height / 2 };
        const p = posRef.current;
        const [hx, hy] = (el.dataset.hot ?? "2,1").split(",").map(Number);
        el.style.display = "block";
        el.style.transform = `translate(${Math.round(p.x * l.scale - l.ox - hx)}px, ${Math.round(p.y * l.scale - l.oy - hy)}px)`;
    }, [zoomRef]);

    const setImage = useCallback((image: CursorImage | null) => {
        imageRef.current = image;
        paint();
        place();
    }, [paint, place]);

    // 游標元素：掛在裁切框裡（不經 React，位置每個手勢事件都在變）。/ The cursor element lives in the clip box, outside React: it moves on every touch event.
    useEffect(() => {
        const host = hostRef.current;
        if (!host) return;
        const el = document.createElement("div");
        el.setAttribute("aria-hidden", "true");
        el.dataset.padCursor = "";
        el.style.cssText = "position:absolute;left:0;top:0;width:64px;height:64px;z-index:3;pointer-events:none;display:none;background-repeat:no-repeat;will-change:transform";
        host.appendChild(el);
        cursorRef.current = el;
        paint();
        return () => {
            el.remove();
            cursorRef.current = null;
        };
    }, [hostRef, paint]);

    useEffect(() => {
        enabledRef.current = enabled;
        place();
        const frame = frameRef.current;
        if (!enabled || !frame) return;
        let state: PadState = PAD_IDLE;
        let holdTimer: ReturnType<typeof setTimeout> | undefined;
        // 兩指：開始時的距離與中心，決定出來之前先不動。/ Two fingers: where they started; nothing happens until the kind is known.
        let pair: { centre: Point; distance: number; kind: TwoFingerKind | null } | null = null;
        // 捏合結束後，手指全部離開前的觸控都不算。/ After a pinch, touches are ignored until every finger is up.
        let spent = false;

        const act = (a: PadAction) => {
            const l = zoomRef.current?.last();
            const s = sink.current;
            const p = posRef.current;
            if (!l || !s || !p) return;
            switch (a.kind) {
                case "move": {
                    // 手指的位移是 CSS px：換成畫面上的位置算（加速、夾在畫面內），再除回遠端像素。
                    // Finger travel is CSS px: work in on-screen px (gain, clamping), then back to remote px.
                    const size = { width: l.content.width * l.scale, height: l.content.height * l.scale };
                    const next = moveCursor({ x: p.x * l.scale, y: p.y * l.scale }, a.dx, a.dy, size);
                    posRef.current = { x: next.x / l.scale, y: next.y / l.scale };
                    s.move(posRef.current);
                    zoomRef.current?.reveal(posRef.current);
                    break;
                }
                case "click":
                    s.button(p, a.button, true);
                    s.button(p, a.button, false);
                    break;
                case "down": s.button(p, "left", true); break;
                case "up": s.button(p, "left", false); break;
                case "scroll": s.wheel(p, a.x, a.y); break;
            }
        };
        const feed = (e: PadEvent) => {
            const r = padStep(state, e);
            state = r.state;
            r.actions.forEach(act);
            place();
        };
        const spread = (t: TouchList) => (t.length >= 2 ? Math.hypot(t[0].clientX - t[1].clientX, t[0].clientY - t[1].clientY) : 0);
        const inFrame = (p: Point): Point => {
            const r = frame.getBoundingClientRect();
            return { x: p.x - r.left, y: p.y - r.top };
        };
        const onTouch = (e: TouchEvent) => {
            // 畫面上的按鈕（縮放鈕、補充鍵列）照常；其餘都是觸控板。/ Controls on the picture keep working; everything else is the touchpad.
            const target = e.target as Element | null;
            if (target?.closest?.("button, [data-pad-pass]")) return;
            // 畫面元件自己的觸控處理（guacamole 的 Touchscreen）收不到，頁面也不捲動。/ The viewer's own touch handling never sees it; the page doesn't scroll.
            e.stopPropagation();
            if (e.cancelable) e.preventDefault();
            const t = performance.now();
            const fingers = e.touches.length;
            const at = fingers ? centre(e.touches) : centre(e.changedTouches);
            if (spent) {
                if (fingers === 0) spent = false;
                return;
            }
            if (e.type === "touchstart") {
                clearTimeout(holdTimer);
                if (fingers === 2) pair = { centre: at, distance: spread(e.touches), kind: null };
                feed({ type: "start", at, fingers, t });
                if (fingers === 1) holdTimer = setTimeout(() => feed({ type: "hold", t: performance.now() }), HOLD_MS);
                return;
            }
            if (e.type === "touchmove") {
                if (fingers === 2 && pair) {
                    if (pair.kind === null) {
                        pair.kind = twoFingerKind(pair, { centre: at, distance: spread(e.touches) });
                        if (pair.kind === "pinch") {
                            // 捏合：交給縮放模組，觸控板這邊的手勢作廢（不會變成右鍵）。/ A pinch goes to the zoom module; the pad's own gesture is dropped (no right-click).
                            state = PAD_IDLE;
                            zoomRef.current?.pinch.begin(inFrame(pair.centre), pair.distance);
                        }
                    }
                    if (pair.kind === "pinch") {
                        zoomRef.current?.pinch.move(inFrame(at), spread(e.touches));
                        return;
                    }
                    if (pair.kind === null) return;
                }
                const before = state.phase;
                feed({ type: "move", at, fingers, t });
                if (state.phase !== before) clearTimeout(holdTimer);
                return;
            }
            clearTimeout(holdTimer);
            if (pair?.kind === "pinch") {
                zoomRef.current?.pinch.end();
                pair = null;
                spent = fingers > 0;
                return;
            }
            if (fingers < 2) pair = fingers === 0 ? null : pair;
            feed({ type: "end", at, fingers, t });
        };
        const types = ["touchstart", "touchmove", "touchend", "touchcancel"] as const;
        for (const ty of types) frame.addEventListener(ty, onTouch, { capture: true, passive: false });
        // 清理時要的是當下那個畫面的送法（session 可能換過），所以刻意讀 ref。/ Cleanup wants the sink of that moment (the session may have changed), so the ref is read on purpose.
        const sinkNow = () => sink.current;
        return () => {
            for (const ty of types) frame.removeEventListener(ty, onTouch, { capture: true });
            clearTimeout(holdTimer);
            if (state.phase === "holding") sinkNow()?.button(posRef.current ?? { x: 0, y: 0 }, "left", false);
            enabledRef.current = false;
            place();
        };
    }, [enabled, frameRef, zoomRef, sink, place]);

    return { place, setImage };
}
