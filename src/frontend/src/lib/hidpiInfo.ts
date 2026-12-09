/**
 * 「HiDPI 是什麼」說明用的數字與示意圖（純函式）。HiDPI 決定向遠端要多少像素：關 = 螢幕的「點」數（CSS 像素），
 * 開 = 螢幕真正的像素（最多 2 倍，`pixelRatioFor`），兩者都再套站台上限（`clampSize`，和實際連線同一個算式）。
 * The numbers and the sample picture behind "What HiDPI does" (pure). HiDPI decides how many pixels Telepy asks the
 * remote for: off = the screen's points (CSS pixels), on = its real pixels (at most 2×), both within the site's
 * limit, with the same arithmetic a session uses.
 */
import { clampSize, pixelRatioFor, type FixedSize } from "./desktopDisplay.ts";

export interface HidpiFacts {
    /** 螢幕的點數（CSS 像素）。/ The screen in points (CSS pixels). */
    screen: FixedSize;
    /** 螢幕真正的像素。/ The screen's real pixels. */
    physical: FixedSize;
    /** HiDPI 開著時用的倍率（1–2）。/ The factor HiDPI uses (1–2). */
    factor: number;
    /** 這台螢幕上開不開有沒有差（倍率大於 1）。/ Whether the switch changes anything on this screen. */
    matters: boolean;
    /** 全螢幕、HiDPI 關時向遠端要的大小。/ What a full-screen session asks for with HiDPI off. */
    off: FixedSize;
    /** 開的時候想要的大小（套上限之前）。/ What it wants with HiDPI on, before the limit. */
    wanted: FixedSize;
    /** 開的時候實際要的大小。/ What it asks for with HiDPI on. */
    on: FixedSize;
    /** 站台上限把「開」的要求縮小了。/ The site's limit made the "on" request smaller. */
    limited: boolean;
    max: number | null;
}

export function hidpiFacts(screen: FixedSize, devicePixelRatio: number, max: number | null): HidpiFacts {
    const ratio = devicePixelRatio > 0 ? devicePixelRatio : 1;
    const factor = pixelRatioFor(true, ratio);
    const round = (s: FixedSize, f: number) => ({ width: Math.round(s.width * f), height: Math.round(s.height * f) });
    const within = (s: FixedSize) => (max ? clampSize(s.width, s.height, max) : s);
    const wanted = round(screen, factor);
    const on = within(wanted);
    return {
        screen,
        physical: round(screen, ratio),
        factor,
        matters: factor > 1.01,
        off: within(screen),
        wanted,
        on,
        limited: on.width < wanted.width || on.height < wanted.height,
        max,
    };
}

/** 倍率的寫法：2、1.5、1.25。/ How a factor is written. */
export function factorText(f: number): string {
    return String(Math.round(f * 100) / 100);
}

/* ── 示意圖：同一個字母在 n×n 的格子上的樣子（每格取中心點）。8×8 是「關」（遠端一格佔螢幕 2×2 格），16×16 是「開」。
 * The sample: one letter on an n×n grid, each cell sampled at its centre. 8×8 is "off" (one remote pixel over 2×2
 * screen pixels), 16×16 is "on". */

type Point = [number, number];
/** 字母 A 的三筆（單位正方形裡）。/ The three strokes of a letter A in the unit square. */
const STROKES: [Point, Point][] = [
    [[0.5, 0.1], [0.14, 0.9]],
    [[0.5, 0.1], [0.86, 0.9]],
    [[0.29, 0.62], [0.71, 0.62]],
];
const STROKE_HALF = 0.075;

function distance(p: Point, [a, b]: [Point, Point]): number {
    const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    const t = Math.max(0, Math.min(1, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy)));
    return Math.hypot(p[0] - (a[0] + t * dx), p[1] - (a[1] + t * dy));
}

/** `rows[y][x]` = 那一格有沒有墨。/ Whether each cell is inked. */
export function sampleGlyph(n: number): boolean[][] {
    return Array.from({ length: n }, (_, y) => Array.from({ length: n }, (_, x) => STROKES.some((s) => distance([(x + 0.5) / n, (y + 0.5) / n], s) <= STROKE_HALF)));
}
