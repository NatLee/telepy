/**
 * 「遠端的解析度為什麼是這個數字」（純函式）：你的螢幕 → 畫面框 → 向遠端要的 → 遠端實際的 → 顯示比例，
 * 並指出是哪一環讓它不等於螢幕（還沒全螢幕、HiDPI 關著、站台上限、遠端自己決定 / 沒照做）。
 * 「設定」面板與顯示選單裡的解析度說明用它；遠端桌面與遠端瀏覽器共用。
 * Why the remote has the resolution it has (pure): your screen → the picture frame → what Telepy asked for → what
 * the remote really has → the display scale, naming the link that keeps it from being the screen's own (not full
 * screen yet, HiDPI off, the site's limit, a remote that decides or did not follow). Used by the remote desktop's Settings panel and the remote browser's Display menu.
 */

export interface Size {
    width: number;
    height: number;
}

export interface ChainInput {
    /** 這個視窗所在螢幕的大小（CSS 像素）。/ The monitor this window is on, in CSS pixels. */
    screen: Size;
    /** devicePixelRatio。 */
    ratio: number;
    /** 畫面框（CSS 像素）；null = 還沒量到。/ The picture frame in CSS pixels. */
    frame: Size | null;
    /** Telepy 向遠端要的大小；null = 不要求（遠端自己決定）。/ What Telepy asks the remote for; null = it does not ask. */
    asked: Size | null;
    /** 套站台上限之前想要的大小。/ The same before the site's limit. */
    wanted: Size | null;
    /** 遠端現在的大小；null = 還沒有畫面。/ The remote's size now. */
    remote: Size | null;
    full: boolean;
    /** 使用者選了固定的解析度（不跟著框）。/ The person chose a fixed resolution (it does not follow the frame). */
    fixed?: boolean;
    /** Telepy 現在沒要求，但有個設定打開後會要求（VNC 的「也要求改大小」）。/ Telepy does not ask now, but a setting would make it ask (VNC's resize option). */
    couldAsk?: boolean;
    /** null = 這種畫面沒有 HiDPI 選項。/ null = no HiDPI choice for this picture. */
    hidpi: boolean | null;
}

/**
 * - exact：遠端和螢幕一樣大（實體像素）。
 * - matches：遠端和畫面框一樣大（全螢幕、HiDPI 開到上限等其餘情況）。
 * - hidpiOff：全螢幕、遠端 = 螢幕的 CSS 大小，但螢幕實際像素更多。
 * - notFull：還在視窗裡，畫面框比螢幕小。
 * - fixed：使用者選了固定的解析度。
 * - siteLimit：站台上限把要求縮小了。
 * - remoteKept：要了，但遠端維持自己的大小。
 * - remoteDecides：Telepy 不要求，遠端自己決定。
 * - couldAsk：同上，但有設定可以打開（下次連線起要求遠端跟著改）。
 * - waiting：還沒有畫面。
 */
export type ChainNote = "exact" | "matches" | "hidpiOff" | "notFull" | "fixed" | "siteLimit" | "remoteKept" | "remoteDecides" | "couldAsk" | "waiting";
export type ChainTone = "ok" | "info" | "warning";
/** 解析度是在哪一列變小的。/ The row where the resolution got smaller. */
export type ChainRow = "screen" | "frame" | "asked" | "remote";

export interface Chain {
    /** 螢幕的實體像素（CSS 大小 × ratio）。/ The monitor's device pixels. */
    physical: Size;
    /** 實體像素和 CSS 大小不同（Retina、系統縮放、瀏覽器縮放）。/ Device pixels differ from the CSS size. */
    scaled: boolean;
    note: ChainNote;
    tone: ChainTone;
    weak: ChainRow | null;
}

/** 伺服器會把寬高湊成偶數或 4 的倍數，差幾個像素算一樣。/ Servers round to even numbers or multiples of four. */
const TOLERANCE = 4;
export function near(a: Size | null, b: Size | null): boolean {
    return !!a && !!b && Math.abs(a.width - b.width) <= TOLERANCE && Math.abs(a.height - b.height) <= TOLERANCE;
}

export function physicalSize(screen: Size, ratio: number): Size {
    const r = ratio > 0 ? ratio : 1;
    return { width: Math.round(screen.width * r), height: Math.round(screen.height * r) };
}

export function resolutionChain(i: ChainInput): Chain {
    const physical = physicalSize(i.screen, i.ratio);
    const scaled = !near(physical, i.screen);
    const done = (note: ChainNote, tone: ChainTone, weak: ChainRow | null): Chain => ({ physical, scaled, note, tone, weak });
    if (!i.remote) return done("waiting", "info", null);
    if (!i.asked) return done(i.couldAsk ? "couldAsk" : "remoteDecides", "info", "remote");
    if (!near(i.asked, i.remote)) return done("remoteKept", "warning", "remote");
    if (i.wanted && !near(i.wanted, i.asked)) return done("siteLimit", "warning", "asked");
    if (near(i.remote, physical)) return done("exact", "ok", null);
    if (i.fixed) return done("fixed", "info", "asked");
    if (!i.full) return done("notFull", "info", "frame");
    if (scaled && i.hidpi === false && near(i.remote, i.screen)) return done("hidpiOff", "info", "asked");
    return done("matches", "ok", null);
}

/** 「1920×1080」。 */
export function sizeText(s: Size | null | undefined): string {
    return s ? `${Math.round(s.width)}×${Math.round(s.height)}` : "—";
}
