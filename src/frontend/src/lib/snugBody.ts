/**
 * 對話框內容區「只差一點點」的處理：內容超出的量不比底部留白多時，超出的只是留白，沒有東西被擋住——這時留白讓出放不下的那一些，
 * 整頁剛好放得下，就不會出現只捲幾 px 的捲軸。超出更多（真的有內容在下面）就照常捲動，配「往下還有」。
 * A dialog body that "only just" overflows: when it overflows by no more than its bottom padding, nothing but padding is
 * hidden — the padding gives way by what doesn't fit, so everything does, instead of a scrollbar that moves a few pixels.
 * A larger overflow (real content below) scrolls as usual, with "More below".
 */

/**
 * 底部留白該剩多少；`null` = 照平常的。`overflow` = 留白照平常時的 scrollHeight − clientHeight，`pad` = 平常的底部留白。只讓出放不下的那一些：整塊
 * 一次收掉的話，頁尾慢慢長高時（等待的那一行展開）整個對話框會突然矮一截。多讓 1 px 是因為那兩個數字都取了整數。
 * What is left of the bottom padding; `null` = as usual. `overflow` = scrollHeight − clientHeight with the usual padding, `pad` = that padding. Only what
 * doesn't fit goes: with all of it gone at once, a dialog whose footer grows (the line of a wait unfolds) got shorter in one frame. One pixel more,
 * because both of those numbers are rounded.
 */
export function snugPadding(overflow: number, pad: number): number | null {
    return overflow > 0.5 && overflow <= pad + 0.5 ? Math.max(0, pad - overflow - 1) : null;
}
