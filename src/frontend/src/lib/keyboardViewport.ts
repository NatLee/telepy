/**
 * 手機的系統鍵盤開著沒、看得到的畫面底緣在哪裡（純函式，`hooks/useKeyboardViewport.ts` 與 `MobileKeyboard` 用）。
 * - 開著沒，看 visualViewport 比「這個寬度下量過最高的可見高度」矮多少（也比 innerHeight）：iPhone 安裝版鍵盤打開時
 *   innerHeight 跟著縮成 vv.height，只比 innerHeight 會以為鍵盤收著，特殊鍵列底下就多畫一段 home 橫條的空白。
 * - 底緣 = `vv.offsetTop + vv.height`，是版面視窗（`position: fixed` 與 `getBoundingClientRect` 用的座標）裡的位置。
 *   特殊鍵列用 `fixed` 貼在這裡，終端機留的空間 = 它自己的底 − 特殊鍵列的頂，兩個都是畫面上量到的，
 *   不靠「容器底 = 100dvh = innerHeight、文件沒有捲動」這些假設。iPhone 上這些假設不成立：鍵盤開著時文件還能捲、
 *   100dvh 也不一定等於 innerHeight，以前用 `absolute` + 算出來的高度，捲到底時特殊鍵列和鍵盤之間就多一段空白。
 * Whether the phone's keyboard is open, and where the visible bottom edge is (pure). Open comes from how much
 * shorter the visual viewport is than the tallest visible height seen at this width (and than innerHeight): in an
 * installed iPhone app innerHeight shrinks to vv.height when the keyboard opens, so comparing with innerHeight
 * alone read "closed" and drew the home-indicator blank under the key bar. The edge is
 * `vv.offsetTop + vv.height` in layout-viewport coordinates (what `position: fixed` and `getBoundingClientRect`
 * use): the bar is fixed there, and the terminal's room is its own bottom minus the bar's top, both measured on
 * screen, instead of assuming container bottom = 100dvh = innerHeight with an unscrolled document. On an iPhone
 * neither holds with the keyboard open (the document still scrolls; 100dvh need not equal innerHeight), and the
 * old absolute bar with a computed lift left a blank strip above the keyboard once the page was scrolled down.
 */

/** 比這小的差是位址列 / 工具列在動，不是鍵盤。/ Smaller differences are the browser's bars moving, not a keyboard. */
export const KEYBOARD_MIN_HEIGHT = 80;

export interface KeyboardViewport {
    open: boolean;
    /** 看得到的底緣，在版面視窗座標裡（px）。/ The visible bottom edge in layout-viewport coordinates (px). */
    bottom: number;
}

/** 底緣一律是看得到的底（鍵盤收起時也是：位址列縮放時 innerHeight 會落在看得到的範圍外）；80px 只用來判斷鍵盤開著沒。
 *  `tallest` = 這個寬度下量過最高的 vv.height（沒給就只比 innerHeight）。
 *  The edge is always the visible bottom (with the keyboard closed too: while the browser's bars move, innerHeight
 *  can lie outside what is visible); the 80px threshold only decides whether the keyboard is open. `tallest` is the
 *  tallest vv.height seen at this width (without it, innerHeight alone). */
export function keyboardViewport(innerHeight: number, viewportHeight: number, offsetTop: number, tallest = 0): KeyboardViewport {
    const full = Math.max(innerHeight, tallest);
    return { open: full - viewportHeight > KEYBOARD_MIN_HEIGHT, bottom: Math.round(offsetTop + viewportHeight) };
}

/** 終端機底下要留的空間：它的底比特殊鍵列的頂低多少。/ The room under the terminal: how far its bottom is below the bar's top. */
export function reserveBelow(areaBottom: number, barTop: number): number {
    return Math.max(0, Math.round(areaBottom - barTop));
}
