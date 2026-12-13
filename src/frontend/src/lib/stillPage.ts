/**
 * 手機終端機頁「整頁不動」的判斷（純函式，`hooks/useStillPage.ts` 用）。
 * 手指拖動時，從碰到的元素往外找：有一層還能往這個方向捲（列表、檔案清單、特殊鍵列那一排），就讓它捲；
 * 一層都沒有（終端機本身、標題列、捲到頭的列表），就擋下來，不讓整頁被拖走。
 * iPhone 上整頁被拖動時，鍵盤開著的可見範圍會跟著移，特殊鍵列追著跳；鍵盤收著時頁面被拉走，特殊鍵列掉出畫面。
 * Whether a drag on the phone terminal page may move something (pure). From the touched element outwards: if a
 * layer can still scroll that way (a list, the file list, the accessory bar's row), it scrolls; if none can (the
 * terminal itself, the header, a list at its end), the drag is stopped so the page itself does not move. On an
 * iPhone a dragged page moves the visible area under an open keyboard, with the key bar chasing it, and with
 * the keyboard closed it pulled the bar off the screen.
 */

export interface ScrollBox {
    overflowX: string;
    overflowY: string;
    scrollTop: number;
    scrollLeft: number;
    scrollHeight: number;
    scrollWidth: number;
    clientHeight: number;
    clientWidth: number;
}

const SCROLLS = new Set(["auto", "scroll", "overlay"]);

/**
 * 這一層能不能順著手指捲。dx / dy 是手指移動的量（往下拖 dy > 0 = 內容要往上捲回去，所以要 scrollTop > 0）。
 * Whether this box can scroll along the finger. dx / dy is how far the finger moved (dragging down, dy > 0,
 * reveals what is above, so it needs scrollTop > 0).
 */
export function scrollsAlong(box: ScrollBox, dx: number, dy: number): boolean {
    if (Math.abs(dy) >= Math.abs(dx)) {
        if (dy === 0 || !SCROLLS.has(box.overflowY)) return false;
        return dy > 0 ? box.scrollTop > 0 : box.scrollTop + box.clientHeight < box.scrollHeight - 1;
    }
    if (!SCROLLS.has(box.overflowX)) return false;
    return dx > 0 ? box.scrollLeft > 0 : box.scrollLeft + box.clientWidth < box.scrollWidth - 1;
}
