/**
 * 分頁清單「保留整頁高度」的純函式：同一個條件（每頁筆數、搜尋 / 篩選、容器寬度）下看過最高的一頁有多高，就一直留那麼高，
 * 最後一頁筆數少也不縮——不然清單下面的頁碼列會往上跳，對話框會跟著變矮。條件一變就從現在這一頁的高度重新算。
 * `pageHold.test.ts` 有測試。
 * The pure half of "a paged list keeps a whole page's height": under one condition (page size, search / filter,
 * container width) the tallest page seen so far is the height kept, so a shorter last page does not shrink the list —
 * otherwise the pager below jumps up and a dialog gets shorter. A new condition starts again from the current page.
 */
export interface Hold {
    key: string;
    width: number;
    height: number;
}

export const NO_HOLD: Hold = { key: "", width: 0, height: 0 };

/** 量到一次之後要留的高度。/ The height to keep after one measurement. */
export function nextHold(prev: Hold, key: string, width: number, height: number): Hold {
    if (prev.key !== key || prev.width !== width) return { key, width, height };
    return height > prev.height ? { key, width, height } : prev;
}
