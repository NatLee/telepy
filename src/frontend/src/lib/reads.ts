/**
 * 一頁（或一個視窗）的同一份資料會讀很多次：打開時、通知來時、自己改完之後、可能漏了通知時。怎麼讀才不會越讀越舊、也不打斷
 * 人，規則都在這裡；`reads.test.ts` 有測試，React 的部分是 `hooks/useReads.ts`。清單的寫入也要排順序的用 `useOrderedList`。
 * What one page (or dialog) shows is read many times: on opening, on a notice, after a change of one's own, when notices
 * may have been missed. How that never puts older data back and never interrupts anybody is decided here; tested in
 * `reads.test.ts`, the React half is `hooks/useReads.ts`. A list whose writes need ordering too uses `useOrderedList`.
 *
 * - 答案說的是問的那一刻：比畫面上那份更早問的，晚到也不算；問了之後才來的變更（`changed`）比它新，放上去之後再套一次。
 *   An answer tells of the moment it was asked for: one asked before the one shown does not count, however late it comes,
 *   and a change that came after the question (`changed`) is newer, so it is made once more on top of the answer.
 * - 換了對象、關掉、離開（`reset`）：之前問的都不算了，失敗也不用說。
 *   Another subject, closed, gone (`reset`): nothing asked before counts any more, not even that it failed.
 * - 有人在等的讀取（打開、重新整理）才顯示讀取中、讀不到才說；背景的（`quiet`）都不出聲。讀不到時畫面上的都留著。
 *   Only a read somebody waits for (opening, Refresh) shows that it runs and says that it failed; one in the background
 *   (`quiet`) does neither. What is on screen stays when a read fails.
 */

/** 放上畫面了；有更新的、或已經不算了；讀不到。/ On screen; something newer is, or it no longer counts; could not be read. */
export type ReadOutcome = "shown" | "overtaken" | "failed";

export interface ReadOptions {
    /** 背景的重讀：沒有人在等。/ A read in the background: nobody waits for it. */
    quiet?: boolean;
    /** 有人在等、卻讀不到（丟出來的錯誤有話就帶著）。/ Somebody waits and it could not be read (with what the thrown error says). */
    failed?: (message?: string) => void;
}

export interface Reads {
    /** 讀一次。`ask` 回 null 或丟錯 = 讀不到。/ Read once. `ask` answering null, or throwing, is a read that failed. */
    read<T>(ask: () => Promise<T | null | undefined>, show: (answer: T) => void, options?: ReadOptions): Promise<ReadOutcome>;
    /** 通知或自己的動作改了畫面：`apply` 做這個改變（可能做兩次）。/ A notice or an own action changes what is shown: `apply` makes the change (it may run twice). */
    changed(apply: () => void): void;
    reset(): void;
}

/** `waiting` = 有沒有人在等，變了就叫。/ `waiting` is called whenever somebody starts or stops waiting. */
export function reads(waiting: (on: boolean) => void): Reads {
    // 每一次讀取、每一個變更都有一個號碼，越晚越大。/ Every read and every change has a number, later = larger.
    let clock = 0;
    let shown = 0;
    // 有人在等的那一次；0 = 沒有。/ The read somebody waits for; 0 = none.
    let awaited = 0;
    // 換過幾次對象。/ How many times the subject changed.
    let subject = 0;
    const onTheirWay = new Set<number>();
    let since: { at: number; apply: () => void }[] = [];
    const over = () => {
        if (awaited === 0) return;
        awaited = 0;
        waiting(false);
    };
    return {
        read: async (ask, show, { quiet = false, failed } = {}) => {
            const n = ++clock;
            onTheirWay.add(n);
            if (!quiet) {
                awaited = n;
                waiting(true);
            }
            let answer: Awaited<ReturnType<typeof ask>> = null;
            let message: string | undefined;
            try {
                answer = await ask();
            } catch (e) {
                message = e instanceof Error && e.message ? e.message : undefined;
            }
            onTheirWay.delete(n);
            const newer = since.filter((c) => c.at > n);
            since = since.filter((c) => c.at > Math.min(...onTheirWay));
            if (answer === null || answer === undefined) {
                if (awaited === n) {
                    over();
                    failed?.(message);
                }
                return n > shown ? "failed" : "overtaken";
            }
            if (n <= shown) return "overtaken";
            shown = n;
            // 等更早那一次的人也有答案了。/ Whoever waited for an earlier one has an answer now.
            if (awaited <= n) over();
            const mine = subject;
            show(answer);
            // 放上去的時候換了對象：後面的變更是前一個的。/ The subject changed as it was put up: the changes left are the one before's.
            for (const c of newer) if (subject === mine) c.apply();
            return "shown";
        },
        changed: (apply) => {
            apply();
            if (onTheirWay.size > 0) since.push({ at: ++clock, apply });
        },
        reset: () => {
            subject++;
            shown = clock;
            since = [];
            over();
        },
    };
}
