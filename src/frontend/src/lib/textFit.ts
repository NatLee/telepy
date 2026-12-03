/**
 * 文字排得好不好：用瀏覽器給的每一段方塊（`Range.getClientRects()`）算出幾行、有沒有把一個字從中間切開、是不是被擠成一行
 * 一兩個字。路徑圖用它判斷橫排放不放得下（放不下就改直排），測試直接餵方塊。
 * How well text is laid out, from the boxes the browser reports (`Range.getClientRects()`): how many lines, whether a
 * word was split, whether it was squeezed to one or two characters a line. The path diagram uses it to decide whether
 * its row fits (else it goes vertical); the tests feed boxes directly.
 */

export interface Box {
    top: number;
    bottom: number;
    width: number;
}

/** 幾行：上下有重疊的方塊算同一行（行內 code 小方塊比字高一點，不算新的一行）。/ Lines: boxes that overlap vertically are one line. */
export function lineCount(boxes: readonly Box[]): number {
    const rs = boxes.filter((b) => b.width > 0.5).sort((a, b) => a.top - b.top);
    let n = 0;
    let bottom = -Infinity;
    for (const b of rs) {
        if (b.top >= bottom - 2) {
            n++;
            bottom = b.bottom;
        } else bottom = Math.max(bottom, b.bottom);
    }
    return n;
}

/** 被擠成一行只剩一兩個字（至少三行，平均每行不到 2.5 個字）。/ Squeezed to one or two characters a line (three lines or more, under 2.5 characters each). */
export function squeezed(text: string, lines: number): boolean {
    const chars = [...text.replace(/\s/g, "")].length;
    return chars >= 3 && lines >= 3 && chars / lines < 2.5;
}

/** 這段文字裡的「字」（英數、連字號、底線、點、冒號連在一起的），斷在中間就難看。/ The words in a text (letters and digits joined by - _ . :) that look wrong when split. */
export function words(text: string): { start: number; end: number }[] {
    return [...text.matchAll(/[A-Za-z0-9][A-Za-z0-9_.:-]*[A-Za-z0-9]/g)].filter((m) => m[0].length <= 24).map((m) => ({ start: m.index!, end: m.index! + m[0].length }));
}
