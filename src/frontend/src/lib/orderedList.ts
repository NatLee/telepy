/**
 * 頁面上的一份清單＝伺服器最新的答案（#734）。純邏輯，`orderedList.test.ts`（每個找到過的競態是表裡的一列）。
 * A list on a page is the server's newest answer (#734). Pure; `orderedList.test.ts` (each race found is a row).
 *
 * 規則 / The rule:
 * - 讀取、以及會改清單的寫入，都在送出時取號；一個答案只有在比已套用的都新時才套用（寫入的答案可以是整份清單，也可以是
 *   一個「改法」，例如更新或拿掉一筆）。/ Reads and writes that change the list take a number when sent; an answer is
 *   applied only when newer than everything applied (a write's answer is the whole list or a change, such as one item
 *   updated or removed).
 * - 寫入成功時，作廢「還在路上的讀取」（寫入途中送出的，伺服器可能在寫入之前就回答了）；還在路上的其他寫入不受影響。
 *   / When a write succeeds, the reads still on their way are voided (one sent mid-write may have been answered before
 *   the write); other writes on their way are not touched.
 * - 寫入的答案沒套用（有更新的已經套用了，或它沒帶答案）、或作廢了讀取，就再讀一次。/ The list is read again when the
 *   write's answer was not applied (something newer was, or it carried none) or a read was voided.
 * - 寫入彼此重疊時，伺服器處理的順序不一定是送出的順序：最後一個重疊的寫入完成後再讀一次。/ When writes overlap,
 *   the server need not process them in the order sent: the list is read again once the last overlapping write is done.
 * - 換對象（`restart`）開始新的一代：上一代的讀取與寫入完成時什麼都不動。/ Another subject (`restart`) starts a new
 *   generation: reads and writes of the previous one change nothing when they finish.
 */

/** 寫入完成後該怎麼做。/ What to do once a write is done. */
export interface WriteSettled {
    /** 把寫入帶回來的答案放上畫面。/ Put the write's answer on screen. */
    apply: boolean;
    /** 再讀一次清單。/ Read the list once more. */
    reread: boolean;
}

export interface ListOrder {
    /** 讀取送出：取號。/ A read is sent: take its number. */
    read(): number;
    /** 讀取回來了：要不要套用。/ A read came back: apply it? */
    readDone(n: number): boolean;
    /** 讀取失敗了：這個失敗還要不要說（沒被作廢、也沒有更新的套用過）。/ A read failed: is it worth reporting (not
     *  voided, nothing newer applied)? */
    readFailed(n: number): boolean;
    /** 寫入送出：取號。/ A write is sent: take its number. */
    write(): number;
    /**
     * 寫入完成。`answer` = 帶回整份清單或一個改法；`local` = 送出前已經先改了畫面（失敗時要重讀才回得去）。
     * A write is done. `answer` = it brought back the whole list or a change; `local` = the screen was changed before
     * sending (on failure only a re-read puts it back).
     */
    writeDone(n: number, outcome: { ok: boolean; answer: boolean; local?: boolean }): WriteSettled;
    /** 換了對象（另一條通道、另一個人、重開）：之前送出的全部不算了。/ Another subject (another tunnel, another person,
     *  reopening): everything sent before no longer counts. */
    restart(): void;
}

export function listOrder(): ListOrder {
    let issued = 0;
    let applied = 0;
    // 這個號碼以前的都屬於上一代。/ Numbers up to this one belong to an earlier generation.
    let floor = 0;
    // 還在路上的讀取，與被寫入作廢的讀取。/ Reads on their way, and reads a write voided.
    const reads = new Set<number>();
    const voided = new Set<number>();
    // 這一代還在路上的寫入，與它們有沒有重疊過。/ This generation's writes on their way, and whether they overlapped.
    const writes = new Set<number>();
    let overlapped = false;
    return {
        read: () => {
            issued += 1;
            reads.add(issued);
            return issued;
        },
        readDone: (n) => {
            reads.delete(n);
            if (voided.delete(n) || n <= floor || n <= applied) return false;
            applied = n;
            return true;
        },
        readFailed: (n) => {
            reads.delete(n);
            const wasVoided = voided.delete(n);
            return !wasVoided && n > floor && n > applied;
        },
        write: () => {
            issued += 1;
            if (writes.size > 0) overlapped = true;
            writes.add(issued);
            return issued;
        },
        writeDone: (n, { ok, answer, local = false }) => {
            // 上一代的寫入：什麼都不動（新一代的讀取不受它影響）。/ A write of an earlier generation: nothing changes (the
            // new generation's reads are not touched).
            if (n <= floor) return { apply: false, reread: false };
            writes.delete(n);
            // 重疊的寫入都做完了：伺服器的順序不一定是送出的順序，再讀一次。/ The overlapping writes are all done: the
            // server's order need not be the order sent, so read once more.
            const settleOverlap = overlapped && writes.size === 0;
            if (settleOverlap) overlapped = false;
            // 沒寫成：畫面還是對的，除非送出前先改了它。/ Nothing written: the screen is still right, unless it was
            // changed before sending.
            if (!ok) return { apply: false, reread: local || settleOverlap };
            const apply = answer && n > applied;
            if (apply) applied = n;
            // 還在路上的讀取作廢（寫入途中送出的可能在寫入之前就被回答了）；其他寫入不受影響。/ Reads on their way are voided
            // (one sent mid-write may have been answered before the write); other writes are not touched.
            const anyVoided = reads.size > 0;
            for (const r of reads) voided.add(r);
            reads.clear();
            return { apply, reread: !apply || anyVoided || settleOverlap };
        },
        restart: () => {
            floor = issued;
            reads.clear();
            voided.clear();
            writes.clear();
            overlapped = false;
        },
    };
}
