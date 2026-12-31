/**
 * 一頁（或一個視窗）的同一份資料怎麼重讀（規則在 `lib/reads.ts`）。`waiting` = 有人在等的讀取還沒回來（讀取中的畫面看它）；
 * 離開這一頁時，問過的都不算了。對象換了（另一條通道、另一個篩選、重新打開）要自己先 `reset()` 再讀。
 * How one page's (or dialog's) data is read again (the rule is `lib/reads.ts`). `waiting` = a read somebody waits for is
 * not back yet (what a loading state goes by); leaving the page voids whatever was asked. When the subject changes
 * (another tunnel, another filter, opened again), `reset()` first, then read.
 *
 * `opens` = 一打開就在讀：第一次讀取開始前也算在等（不會先閃一下「沒有資料」）。
 * `opens` = it opens reading: counts as waiting before the first read starts too (no flash of "nothing here").
 */
import { useEffect, useState } from "react";
import { reads } from "@/lib/reads";

export function useReads(opens = false) {
    const [waiting, setWaiting] = useState(opens);
    const [{ read, changed, reset }] = useState(() => reads(setWaiting));
    useEffect(() => reset, [reset]);
    return { waiting, read, changed, reset };
}
