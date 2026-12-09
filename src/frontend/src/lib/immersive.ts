/**
 * 遠端畫面的三種版面（純函式；遠端桌面與遠端瀏覽器共用）：
 * - page：留在頁面裡。
 * - fill：佔滿瀏覽器視窗（蓋住側欄與頁首），工具列還在版面裡。
 * - full：全螢幕 —— 工具列離開版面，變成頂端的連線列（平常收起來），畫面框 = 整個螢幕，
 *   所以跟著框走的遠端（RDP、會改大小的 VNC、遠端瀏覽器）要到的就是螢幕的解析度。
 * How a remote picture sits on the page (pure; shared by the remote desktop and the remote browser): in the page,
 * filling the browser window with the toolbar still in the layout, or full screen, where the toolbar leaves the
 * layout and becomes a connection bar at the top edge, so the picture frame is the whole screen and a remote
 * that follows the frame gets the screen's resolution.
 */

export type ViewMode = "page" | "fill" | "full";

/**
 * 全螢幕是怎麼來的 / How full screen was reached:
 * - native：Telepy 用 Fullscreen API 開的（Chromium 上還能鎖住系統鍵）。
 * - browser：瀏覽器自己的全螢幕（F11）加上「佔滿視窗」。
 * - window：這個瀏覽器不給全螢幕（iPhone），只佔滿視窗、收起工具列。
 */
export type FullKind = "native" | "browser" | "window";

export interface ViewInput {
    /** 選了「佔滿瀏覽器視窗」。/ "Fill the browser window" is on. */
    fill: boolean;
    /** 按了全螢幕，但瀏覽器沒有給（沒有 API，或拒絕了）。/ Full screen was asked for and the browser did not give it. */
    wantFull: boolean;
    /** Telepy 開的全螢幕正在生效。/ The full screen Telepy asked for is in effect. */
    nativeFull: boolean;
    /** 瀏覽器自己在全螢幕（`display-mode: fullscreen`）。/ The browser itself is in full screen. */
    browserFull: boolean;
}

export interface View {
    mode: ViewMode;
    kind: FullKind | null;
}

export function viewOf(i: ViewInput): View {
    if (i.nativeFull) return { mode: "full", kind: "native" };
    if (i.wantFull) return { mode: "full", kind: "window" };
    if (i.fill && i.browserFull) return { mode: "full", kind: "browser" };
    if (i.fill) return { mode: "fill", kind: null };
    return { mode: "page", kind: null };
}

/**
 * Esc 會到哪裡（連線列上的說明用）/ Where Esc goes, for the bar's note:
 * - remote：送到遠端（系統鍵鎖住了，長按 Esc 才離開；或根本不是 Fullscreen API 的全螢幕）。
 * - leaves：瀏覽器拿去離開全螢幕，遠端收不到。
 */
export type EscGoes = "remote" | "leaves";
export function escGoes(kind: FullKind | null, keysLocked: boolean): EscGoes {
    return kind === "native" && !keysLocked ? "leaves" : "remote";
}

/* ── 連線列的顯示 / 收起 ─────────────────────────────────────────────────────────────────────────────────────────
 * 平常收起來，只留頂端中央一個小把手；滑鼠停在把手上一下、或點它，才滑出來。離開後晚一點收回去；
 * 選單開著（busy）或釘住時不收。剛進全螢幕時先露出幾秒，讓人看到它在哪、怎麼離開。
 * Hidden by default with a small handle at the top centre: resting the pointer on the handle, or tapping it,
 * slides the bar out; it goes back a little after the pointer leaves, never while one of its menus is open or
 * while pinned. On entering full screen it shows for a few seconds so people see where it is and how to leave. */

/** 剛進全螢幕時露出多久。/ How long the bar shows on entering full screen. */
export const INTRO_MS = 3500;
/** 滑鼠要在把手上停多久才滑出來（掠過不算）。/ The pointer must rest on the handle this long (passing over doesn't count). */
export const DWELL_MS = 160;
/** 滑鼠離開後多久收起。/ How long after the pointer leaves the bar hides. */
export const LINGER_MS = 700;
/** 觸控點出來之後沒再碰，多久收起。/ How long a bar opened by touch stays without another touch. */
export const TOUCH_MS = 5000;

export interface BarState {
    shown: boolean;
    /** 到這個時間要做 `next`；null = 沒有排程。/ When `next` is due; null = nothing scheduled. */
    due: number | null;
    next: "show" | "hide" | null;
    /** 在這個時間之前不自己收起（剛進全螢幕的那幾秒）。/ Never hides by itself before this (the first seconds of full screen). */
    hold: number;
}

export const BAR_HIDDEN: BarState = { shown: false, due: null, next: null, hold: 0 };

export type BarEvent =
    /** 進了全螢幕。/ Full screen was entered. */
    | { type: "enter"; at: number }
    /** 滑鼠到了把手上。/ The pointer came onto the handle. */
    | { type: "handle"; at: number }
    /** 點 / 碰了把手（touch = 觸控）。/ The handle was clicked or tapped. */
    | { type: "tap"; at: number; touch: boolean }
    /** 滑鼠在連線列裡，或它的選單剛被操作。/ The pointer is inside the bar. */
    | { type: "over"; at: number }
    /** 滑鼠離開了連線列與把手。/ The pointer left the bar and the handle. */
    | { type: "out"; at: number }
    /** 碰了遠端畫面（觸控）：收起。/ The picture was touched: hide. */
    | { type: "away"; at: number }
    /** 計時器到了；busy = 連線列有選單 / 對話框開著。/ The timer fired; busy = one of the bar's menus or dialogs is open. */
    | { type: "tick"; at: number; busy: boolean };

export function barStep(s: BarState, e: BarEvent): BarState {
    const stay: BarState = { shown: true, due: null, next: null, hold: s.hold };
    switch (e.type) {
        case "enter":
            return { shown: true, due: e.at + INTRO_MS, next: "hide", hold: e.at + INTRO_MS };
        case "handle":
            return s.shown ? stay : { shown: false, due: e.at + DWELL_MS, next: "show", hold: 0 };
        case "tap":
            if (s.shown) return BAR_HIDDEN;
            return { shown: true, due: e.touch ? e.at + TOUCH_MS : null, next: e.touch ? "hide" : null, hold: 0 };
        case "over":
            return s.shown ? stay : s;
        case "out":
            if (!s.shown) return BAR_HIDDEN;
            // 剛進全螢幕的那幾秒不提早收：版面一變（工具列離開版面、重新換行），瀏覽器會替沒動的滑鼠補上「進入」再「離開」。
            // Not before the first seconds are over: when the layout changes (the toolbar leaves it and re-wraps) the
            // browser sends an "enter" and then a "leave" for a pointer that never moved.
            return { shown: true, due: Math.max(s.hold, e.at + LINGER_MS), next: "hide", hold: s.hold };
        case "away":
            return BAR_HIDDEN;
        case "tick":
            if (s.due === null || e.at < s.due) return s;
            if (s.next === "show") return { shown: true, due: null, next: null, hold: 0 };
            // 選單還開著：晚一點再看。/ A menu is still open: look again later.
            if (e.busy) return { shown: true, due: e.at + LINGER_MS, next: "hide", hold: s.hold };
            return BAR_HIDDEN;
    }
}
