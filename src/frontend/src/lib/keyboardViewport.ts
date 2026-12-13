/**
 * 手機的系統鍵盤開著沒、特殊鍵列要往上抬多少（純函式，`hooks/useKeyboardViewport.ts` 用）。
 * - 開著沒，看 visualViewport 比版面視窗矮多少（`innerHeight - vv.height`）：鍵盤開著時這個差不會因為捲動而變。
 * - 抬多少，再扣掉捲動（`vv.offsetTop`）：iPhone 鍵盤開著時頁面還能往下捲，捲到底時版面的底緣就在鍵盤上緣，
 *   一點都不用抬。以前用「抬多少」同時判斷開著沒：捲到底時是 0，被當成鍵盤收起，安裝版的底部空白就冒出來，
 *   夾在特殊鍵列和鍵盤之間；捲到一半（差不到 80px）也被歸零，特殊鍵列掉到鍵盤後面。
 * Whether the phone's keyboard is open, and how far the accessory bar is lifted (pure; used by
 * hooks/useKeyboardViewport.ts). Open is read from how much shorter the visual viewport is than the layout
 * viewport, which scrolling does not change. The lift also subtracts the scroll (`vv.offsetTop`): with the
 * keyboard open an iPhone still scrolls the page, and at the bottom the layout's bottom edge is the keyboard's top,
 * so nothing is lifted. Reading "open" from the lift made a page scrolled to the bottom look like a closed
 * keyboard: the installed app's bottom strip appeared between the bar and the keyboard, and part-way (under 80px)
 * the bar dropped behind the keyboard.
 */

/** 比這小的差是位址列 / 工具列在動，不是鍵盤。/ Smaller differences are the browser's bars moving, not a keyboard. */
export const KEYBOARD_MIN_HEIGHT = 80;

export interface KeyboardViewport {
    open: boolean;
    /** 特殊鍵列離版面視窗底緣多高（px）。/ How far above the layout viewport's bottom the bar sits (px). */
    offset: number;
}

export function keyboardViewport(innerHeight: number, viewportHeight: number, offsetTop: number): KeyboardViewport {
    const open = innerHeight - viewportHeight > KEYBOARD_MIN_HEIGHT;
    if (!open) return { open, offset: 0 };
    return { open, offset: Math.max(0, Math.round(innerHeight - viewportHeight - offsetTop)) };
}
