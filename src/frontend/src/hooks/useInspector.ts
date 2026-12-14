"use client";

/**
 * 金鑰區的檢視視窗狀態：網址說開著哪一把金鑰 / 哪一台裝置；每一筆瀏覽紀錄在 `history.state` 帶著自己的記號
 * （`lib/inspector.ts` 的 `Stamp`），決定 ← 退去哪、✕ 回到哪。換分頁用取代（不多一筆瀏覽紀錄），換成另一把 / 另一台
 * 用推進（上一頁退得回來）。Next 寫 `history.state` 時只留它自己的欄位，所以每次網址變了都把記號補回去。
 * The keys area's inspector state: the URL says which key / device is open; each history entry carries its own stamp
 * in `history.state` (`Stamp` in `lib/inspector.ts`), deciding where ← goes and where ✕ returns. A tab change replaces
 * the URL (no extra history entry); moving to another key / device pushes it (Back returns). Next keeps only its own
 * fields when it writes `history.state`, so the stamp is written back after every URL change.
 */
import { useCallback, useEffect, useMemo, useRef, useSyncExternalStore } from "react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import { backUrl, closeSteps, entryFromParams, markMatches, paramsWith, parseStamp, stampForLanding, stampForPush, urlKey, type InspectorEntry, type OriginMark, type Stamp } from "@/lib/inspector";

const MARK_KEY = "telepy.inspectorOrigin";

function normalised(href: string): string | null {
    try {
        const u = new URL(href, window.location.origin);
        return urlKey(u.pathname, u.searchParams);
    } catch {
        return null;
    }
}

/**
 * 別的頁面帶人到某台裝置的金鑰（或某把金鑰）之前呼叫：這樣 ✕ 會回到那一頁，而不是留在金鑰頁。
 * Call before another page sends someone to a device's keys (or a key): ✕ then returns to that page instead of
 * leaving them on the keys page.
 */
export function markInspectorOrigin(href: string) {
    const url = normalised(href);
    if (!url) return;
    try {
        sessionStorage.setItem(MARK_KEY, JSON.stringify({ url } satisfies OriginMark));
    } catch {
        /* 沒有 sessionStorage：✕ 就留在金鑰頁。/ No sessionStorage: ✕ stays on the keys page. */
    }
}

function readMark(): OriginMark | null {
    if (typeof window === "undefined") return null;
    try {
        const raw = sessionStorage.getItem(MARK_KEY);
        const v = raw ? (JSON.parse(raw) as Partial<OriginMark>) : null;
        return v && typeof v.url === "string" ? { url: v.url } : null;
    } catch {
        return null;
    }
}

/** 一台裝置的金鑰在金鑰區的網址。/ The keys-area URL of one device's keys. */
export function deviceKeysHref(tunnelId: number): string {
    return `/tunnels/keys?view=matrix&device=${tunnelId}`;
}

/**
 * 給 `<Link>` 的 onClick：一般的左鍵點擊才留記號（Ctrl / ⌘ / Shift / 中鍵開新分頁，那邊沒有可以退回的上一頁）。
 * For a `<Link>`'s onClick: only a plain left click leaves the mark (Ctrl / ⌘ / Shift / middle click open a new tab,
 * which has no page to go back to).
 */
export function markOnPlainClick(href: string) {
    return (e: React.MouseEvent) => {
        if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
        markInspectorOrigin(href);
    };
}

/** 從別的頁面帶人到某台裝置的金鑰（✕ 會回到這裡）。/ Send someone to a device's keys from another page (✕ returns here). */
export function goToDeviceKeys(router: { push: (href: string) => void }, tunnelId: number) {
    const href = deviceKeysHref(tunnelId);
    markInspectorOrigin(href);
    router.push(href);
}

const STATE_KEY = "__telepyInspector";
const STAMP_EVENT = "telepy-inspector-stamp";

function readStamp(): Stamp | null {
    if (typeof window === "undefined") return null;
    return parseStamp((window.history.state as Record<string, unknown> | null)?.[STATE_KEY]);
}

/**
 * 把記號寫進現在這一筆（保留 Next 自己的欄位；帶著 `__NA` 的寫入 Next 不會再處理）。
 * Write the stamp into the current entry (Next's own fields kept; a write carrying `__NA` is left alone by Next).
 */
function writeStamp(stamp: Stamp) {
    const state = { ...((window.history.state as Record<string, unknown> | null) ?? {}), [STATE_KEY]: stamp };
    window.history.replaceState(state, "", window.location.href);
    window.dispatchEvent(new Event(STAMP_EVENT));
}

function subscribe(onChange: () => void) {
    window.addEventListener("popstate", onChange);
    window.addEventListener(STAMP_EVENT, onChange);
    return () => {
        window.removeEventListener("popstate", onChange);
        window.removeEventListener(STAMP_EVENT, onChange);
    };
}
const stampSnapshot = () => JSON.stringify(readStamp());
const noStamp = () => "null";

function newFlowId(): string {
    return Math.random().toString(36).slice(2, 10);
}

export function useInspector() {
    const router = useRouter();
    const pathname = usePathname();
    const searchParams = useSearchParams();
    const entry = useMemo(() => entryFromParams(searchParams), [searchParams]);
    const url = urlKey(pathname, searchParams);
    // 這一筆瀏覽紀錄的記號（上一頁 / 下一頁時跟著換）。/ This history entry's stamp (follows Back / Forward).
    const stampJson = useSyncExternalStore(subscribe, stampSnapshot, noStamp);
    const stamp = useMemo(() => parseStamp(JSON.parse(stampJson)), [stampJson]);
    // 正在關：同一次只退一次（連按 Esc、儲存完又關）。/ Closing: go back once only (repeated Esc, a save finishing).
    const closing = useRef(false);

    // 網址變了：自己的導覽已經連記號一起寫好了；沒有記號的（直接打開、重新整理、別的頁面帶進來，或 Next 重寫時丟了）補上。
    // The URL changed: our own navigations wrote their stamp with it; an entry without one (a direct link, a reload,
    // arriving from another page, or Next dropping it on a rewrite) gets a landing stamp.
    useEffect(() => {
        closing.current = false;
        const mark = readMark();
        try {
            sessionStorage.removeItem(MARK_KEY);
        } catch {
            /* nothing to clear */
        }
        if (!entryFromParams(new URLSearchParams(window.location.search))) return;
        if (!readStamp()) writeStamp(stampForLanding(markMatches(mark, url), newFlowId()));
    }, [url]);

    /**
     * 用瀏覽器自己的 History API 換網址（Next 支援，`useSearchParams` 會跟著更新）：網址和記號同一步寫進去，不會有
     * 「網址變了、記號還沒補」的空檔，連點兩個分頁也不會被取消掉一個。都以現在真正的網址為準。
     * Change the URL with the browser's own History API (supported by Next; `useSearchParams` follows): the URL and the
     * stamp are written in one step — no gap where the URL changed and the stamp is missing, and a quick second tab
     * click is never cancelled. Everything is based on the real current URL.
     */
    const go = useCallback(
        (op: "push" | "replace", e: InspectorEntry | null) => {
            const params = new URLSearchParams(window.location.search);
            const here = urlKey(window.location.pathname, params);
            // 換分頁只換「現在網址上的那一個」：已經離開它（關了、換成別的）就不動，免得晚到的回應把它又打開。
            // A tab change only for the entry the URL still shows: once left (closed, another one) nothing happens, so a
            // late answer cannot reopen it.
            const now = entryFromParams(params);
            if (op === "replace" && e !== null && (now === null || now.kind !== e.kind || now.id !== e.id)) return;
            const next = paramsWith(params, e);
            if (urlKey(window.location.pathname, next) === here) return;
            const stampHere = readStamp();
            const openHere = entryFromParams(params) !== null;
            const stamp = e === null ? null : op === "push" ? stampForPush(openHere ? stampHere : null, here, newFlowId()) : stampHere;
            const qs = next.toString();
            const href = qs ? `${window.location.pathname}?${qs}` : window.location.pathname;
            const state = stamp ? { [STATE_KEY]: stamp } : {};
            if (op === "push") window.history.pushState(state, "", href);
            else window.history.replaceState(state, "", href);
            window.dispatchEvent(new Event(STAMP_EVENT));
        },
        []
    );

    /** 打開一把金鑰 / 一台裝置（已開著別的就疊上去，← 退得回來）。/ Open a key / device (on top of what is open; ← returns). */
    const open = useCallback((e: InspectorEntry) => go("push", e), [go]);
    /** 同一個東西換分頁：取代網址，退回來時還在這一頁。/ A tab change: replaces the URL, so going back lands on this tab. */
    const setTab = useCallback((e: InspectorEntry) => go("replace", e), [go]);
    const back = useCallback(() => router.back(), [router]);
    /** ✕ / Esc：回到這次操作開始的地方（只退一次）。/ ✕ / Esc: back to where this flow started (once). */
    const close = useCallback(() => {
        if (closing.current) return;
        closing.current = true;
        const steps = closeSteps(readStamp());
        // 瀏覽紀錄真的有那麼多步才退（記號被帶到新分頁之類的情況，就只把參數拿掉）。/ Only when history really has that many steps.
        if (steps !== null && window.history.length > steps) window.history.go(-steps);
        else go("replace", null);
    }, [go]);

    const previousUrl = entry ? backUrl(stamp) : null;
    const previous = useMemo(() => (previousUrl ? entryFromParams(new URLSearchParams(previousUrl.split("?")[1] ?? "")) : null), [previousUrl]);

    return { entry, open, setTab, back, close, previous };
}
