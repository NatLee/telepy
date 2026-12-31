/**
 * 一份照伺服器答案順序顯示的清單（規則在 `lib/orderedList.ts`，#734）：頁面給「怎麼讀」，寫入時把請求包進 `write`。
 * 讀取與寫入的答案都照送出順序；寫入完成後該重讀就重讀；讀取失敗只有在沒有更新的答案時才報，`retry` 時過一下再試。
 * 頁面不再自己記「寫入中」「漏掉的通知」：通知引起的讀取直接 `load()`（讀不到會說的頁面用 `loadQuietly()`），寫入完成時的
 * 規則會處理它。
 * A list shown in the order of the server's answers (the rule is `lib/orderedList.ts`, #734): the page says how to
 * read and wraps its writes in `write`. Read and write answers apply in the order they were sent; a write reads again
 * when it must; a read failure is reported only while nothing newer was applied, and with `retry` it is tried again a
 * little later. Pages no longer track "a write is on its way" or "a notification was missed": a notification just calls
 * `load()` (`loadQuietly()` on a page that says when a read fails), and the rule at the end of each write takes care of it.
 */
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { listOrder } from "@/lib/orderedList";

/** 一次讀取的結果：清單，或讀不到（`error` = 要顯示的話）。/ One read: the list, or a failure (`error` = what to show). */
export type ListRead<T> = { ok: true; list: T } | { ok: false; error?: string };

/**
 * 一次寫入的結果。答案是 `list`（寫入帶回的整份清單）或 `change`（只回一筆時，怎麼改現在的清單：更新、加上或拿掉那一筆），
 * 都照送出順序套用；兩個都沒有就重讀。`value` = 回給呼叫者的。
 * One write. Its answer is `list` (the whole list it brought back) or `change` (when it answers one item: how to change
 * the current list — update, add or remove that item), applied in the order sent either way; with neither, the list is
 * read again. `value` = what the caller gets.
 */
export interface ListWrite<T, V> {
    ok: boolean;
    list?: T | null;
    change?: ((prev: T) => T) | null;
    value: V;
}

export interface OrderedListOptions<T> {
    initial: T;
    /** 讀一次。/ Read once. */
    read: () => Promise<ListRead<T>>;
    /** 讀取失敗、而且這個失敗還算數時。/ A read failed and the failure still matters. */
    onReadError?: (error: string | undefined) => void;
    /** 讀不到時過一下再試（2 秒起、每次加倍、最多 30 秒）。/ Try a failed read again later (from 2 s, doubling, at most 30 s). */
    retry?: boolean;
    /** false = 不在掛上時讀（例如還沒選對象）。/ false = do not read on mount (say nothing is chosen yet). */
    auto?: boolean;
}

export function useOrderedList<T>({ initial, read, onReadError, retry = false, auto = true }: OrderedListOptions<T>) {
    const [data, setData] = useState<T>(initial);
    const [loaded, setLoaded] = useState(false);
    // 最後一次讀取失敗了（而且還算數），之後還沒有答案放上畫面。/ The last read that mattered failed, and no answer has
    // been put on screen since.
    const [failed, setFailed] = useState(false);
    const order = useRef(listOrder());
    // 頁面每次 render 給的讀法與錯誤處理：在 effect 裡記下（render 時不寫 ref）。/ The read and error handling the page
    // passes on each render: stored in an effect (refs are not written during render).
    const reader = useRef(read);
    const reportError = useRef(onReadError);
    useLayoutEffect(() => {
        reader.current = read;
        reportError.current = onReadError;
    });
    const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
    const wait = useRef(2000);
    const mounted = useRef(true);
    const loadRef = useRef<() => Promise<boolean>>(async () => true);
    // 這一代有沒有一份完整的清單（讀到的、或寫入帶回的整份）：沒有的話，單筆的改法改的是空的，還要再讀。/ Whether this
    // generation has a whole list (read, or brought back whole by a write): without one, a one-item change changed
    // nothing real and the list must still be read.
    const whole = useRef(false);

    /** 讀一次：套用了、被更新的答案取代了（失敗但已經不算數也是）、或失敗。/ Read once: applied, superseded (also a
     *  failure that no longer matters), or failed. */
    const readOnce = useCallback(async (quiet = false): Promise<"applied" | "superseded" | "failed"> => {
        if (timer.current) {
            clearTimeout(timer.current);
            timer.current = null;
        }
        // 已經離開這一頁就不讀了。/ Nothing is read once the page is gone.
        if (!mounted.current) return "superseded";
        const n = order.current.read();
        let r: ListRead<T>;
        try {
            r = await reader.current();
        } catch (e) {
            r = { ok: false, error: e instanceof Error ? e.message : undefined };
        }
        if (r.ok) {
            wait.current = 2000;
            if (!order.current.readDone(n) || !mounted.current) return "superseded";
            setData(r.list);
            whole.current = true;
            setLoaded(true);
            setFailed(false);
            return "applied";
        }
        // 被作廢、有更新的套用過、或已經離開這一頁：這個失敗不用說。/ Voided, something newer applied, or the page is
        // gone: this failure is not worth reporting.
        if (!order.current.readFailed(n) || !mounted.current) return "superseded";
        // 背景的讀不到不算什麼：打開時的那一次可能還在路上。/ One in the background says nothing: the opening read may still be on its way.
        if (!quiet) {
            setLoaded(true);
            setFailed(true);
            reportError.current?.(r.error);
        }
        if (retry) {
            // 同時只有一個計時器。/ One timer at a time.
            if (timer.current) clearTimeout(timer.current);
            const next = wait.current;
            wait.current = Math.min(next * 2, 30000);
            timer.current = setTimeout(() => {
                timer.current = null;
                void loadRef.current();
            }, next);
        }
        return "failed";
    }, [retry]);
    /** 讀取；回答有沒有讀到（被更新的答案取代也算）。/ Read; answers whether it got through (superseded counts). */
    const load = useCallback(async (): Promise<boolean> => (await readOnce()) !== "failed", [readOnce]);
    /** 背景的重讀（通知來了，沒有人在等）：讀不到不說，留著現有的。/ A read in the background (a notice came, nobody waits): a failure is not said, what is there stays. */
    const loadQuietly = useCallback(async (): Promise<void> => void (await readOnce(true)), [readOnce]);
    /**
     * 讀取；回答這次的答案有沒有真的放上畫面（被取代 = 沒有：寫入完成時作廢的讀取，它要帶的資料還沒到）。
     * Read; answers whether this very answer was put on screen (superseded = no: a read voided by a finished write has
     * not brought its data yet).
     */
    const loadApplied = useCallback(async (): Promise<boolean> => (await readOnce()) === "applied", [readOnce]);
    useEffect(() => {
        loadRef.current = load;
    }, [load]);
    useEffect(() => {
        mounted.current = true;
        return () => {
            mounted.current = false;
            if (timer.current) clearTimeout(timer.current);
        };
    }, []);
    // 掛上時讀一次：排到這一輪 render 之後（effect 裡不直接動 state），卸載就取消。/ Read once on mount: scheduled after
    // this render (an effect does not set state directly), cancelled on unmount.
    useEffect(() => {
        if (!auto) return;
        const first = setTimeout(() => void load(), 0);
        return () => clearTimeout(first);
    }, [auto, load]);

    /**
     * 包住一次寫入：送出前取號，完成後照規則套用 / 重讀。`local` = 送出前已經用 `setLocal` 先改了畫面；`fresh` = 要重讀時，
     * 等重讀完才回（呼叫的人接著要依清單做事，例如新增的金鑰要先在清單上）。
     * Wrap one write: its number is taken before sending, and once done the rule decides to apply / read again. `local`
     * = the screen was already changed with `setLocal` before sending; `fresh` = when a re-read is due, return only once
     * it is done (the caller acts on the list next, say a new key must be on it first).
     */
    const write = useCallback(async <V,>(send: () => Promise<ListWrite<T, V>>, opts?: { local?: boolean; fresh?: boolean }): Promise<V> => {
        const n = order.current.write();
        let w: ListWrite<T, V> | undefined;
        let failure: unknown = null;
        try {
            w = await send();
        } catch (e) {
            failure = e ?? new Error("write failed");
        }
        const ok = !!w?.ok;
        const list = ok && w?.list != null ? w.list : null;
        const change = ok && w?.change != null ? w.change : null;
        const settled = order.current.writeDone(n, { ok, answer: list !== null || change !== null, local: opts?.local });
        let reread = settled.reread;
        if (settled.apply && mounted.current) {
            if (list !== null) {
                setData(list);
                whole.current = true;
            } else if (change !== null) {
                setData(change);
                // 改的是還沒讀到的清單：再讀一次。/ It changed a list not read yet: read once more.
                if (!whole.current) reread = true;
            }
            setLoaded(true);
            setFailed(false);
        }
        if (reread && mounted.current) {
            const pending = loadRef.current();
            if (opts?.fresh) await pending;
        }
        if (failure !== null) throw failure;
        // `failure` 是 null 時 `send` 回答了。/ With no `failure`, `send` answered.
        return (w as ListWrite<T, V>).value;
    }, []);

    /** 送出前先改畫面（之後的寫入要帶 `local: true`）。/ Change the screen before sending (the write then takes `local: true`). */
    const setLocal = useCallback((update: (prev: T) => T) => setData(update), []);

    /**
     * 換了對象：之前送出的全部不算了（晚到也不動畫面），重讀。給 `blank` 就先把畫面換成它（不留上一個對象的資料）。
     * Another subject: everything sent before no longer counts (even arriving late it changes nothing); read again.
     * With `blank`, the screen shows that first (nothing of the previous subject stays).
     */
    const restart = useCallback((blank?: T) => {
        order.current.restart();
        whole.current = false;
        if (blank !== undefined) {
            setData(blank);
            setLoaded(false);
            setFailed(false);
        }
        void loadRef.current();
    }, []);

    return { data, loaded, failed, load, loadQuietly, loadApplied, write, setLocal, restart };
}
