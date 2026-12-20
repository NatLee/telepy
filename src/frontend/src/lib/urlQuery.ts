/**
 * 一個跟網址同步的搜尋字（例如金鑰頁的 `?q=`）：打字以畫面為準、網址跟著取代；網址被別的方式換掉就跟著網址。自己剛寫、Next
 * 還沒回報的值記在 `pending`，它們晚到時不算「別的方式」（不然連續打字會被舊值蓋回去）。上一頁 / 下一頁（`popstate`）是
 * 別的方式：清掉 `pending`，只等那一頁帶來的值——不然那個值剛好跟還沒回報的某個值一樣時，會被當成自己的而不跟（#661）。
 * 純函式，`urlQuery.test.ts` 有測試。
 * A search text kept in step with the URL (the keys page's `?q=`): typing is held on screen and the URL replaced
 * alongside; a URL changed some other way is followed. Values written here that Next has not reported yet sit in
 * `pending`, so their late arrival is not "some other way" (else fast typing was put back). Back / Forward
 * (`popstate`) is another way: `pending` is dropped and only the value that entry brings is awaited — else, when it
 * happened to equal an unreported one, it was taken for ours and not followed (#661). Pure; tested.
 */
export interface UrlQueryState {
    /** 畫面上的字。/ The text on screen. */
    q: string;
    /** 上次看到的網址值。/ The URL value last seen. */
    seen: string;
    /** 自己寫了、還沒回報的值（依序）。/ Values written here and not reported yet, in order. */
    pending: string[];
    /** 上一頁 / 下一頁之後在等的值。/ The value awaited after Back / Forward. */
    popped: string | null;
}

export function urlQueryStart(fromUrl: string): UrlQueryState {
    return { q: fromUrl, seen: fromUrl, pending: [], popped: null };
}

/** 網址回報了 `fromUrl`：回傳新的狀態（沒變 = 同一個物件）。/ The URL reported `fromUrl`: the new state (unchanged = the same object). */
export function urlQuerySeen(s: UrlQueryState, fromUrl: string): UrlQueryState {
    if (s.popped !== null) {
        // 上一頁之後：只認那一頁的值；之前寫的晚到時照順序消掉，畫面不動。/ After Back: only that entry's value is
        // followed; earlier writes arriving late are consumed in order and the screen stays.
        if (fromUrl === s.popped) return { q: fromUrl, seen: fromUrl, pending: [], popped: null };
        const late = s.pending.indexOf(fromUrl);
        return late >= 0 ? { ...s, seen: fromUrl, pending: s.pending.slice(late + 1) } : s;
    }
    if (fromUrl === s.seen) return s;
    const at = s.pending.indexOf(fromUrl);
    // 自己寫的值到了：之前的也都過去了。/ One of ours arrived: the earlier ones are past too.
    if (at >= 0) return { ...s, seen: fromUrl, pending: s.pending.slice(at + 1) };
    return { q: fromUrl, seen: fromUrl, pending: [], popped: null };
}

/** 打字：畫面先換，`written` 是寫進網址的值。/ Typing: the screen changes first; `written` is what goes into the URL. */
export function urlQueryTyped(s: UrlQueryState, next: string, written: string): UrlQueryState {
    // 上一頁之後馬上打字：那一頁的值已經排在 `pending` 裡（見 `urlQueryPopped`），晚到時當成自己的，不會蓋掉人打的字。
    // Typing right after Back: that entry's value is already queued in `pending` (see `urlQueryPopped`), so its late
    // arrival counts as ours and does not put back over what was typed.
    return { ...s, q: next, pending: [...s.pending, written].slice(-20), popped: null };
}

/** 上一頁 / 下一頁：那一頁的值馬上顯示，之前寫的都不等了。/ Back / Forward: that entry's value shows at once. */
export function urlQueryPopped(s: UrlQueryState, value: string): UrlQueryState {
    // 之前寫、還沒回報的值留著（照順序，那一頁的值排在最後）：它們晚到時才認得出是自己的。/ Earlier unreported writes stay
    // queued (in order, that entry's value last), so their late arrival is recognised as ours.
    if (value === s.seen) return { q: value, seen: s.seen, pending: s.pending, popped: null };
    return { q: value, seen: s.seen, pending: [...s.pending, value].slice(-20), popped: value };
}
