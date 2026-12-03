/**
 * 「瀏覽器頁 ↗」的一次性記號。終端機頁的網址可以帶 `browserUrl`，讓遠端瀏覽器一開就到那個網頁；但網址誰都能寫——
 * 別人寄來一個帶 `browserUrl` 的連結，點開就會不問一聲地啟動遠端瀏覽器，讓對方的網頁從你裝置的網路位置載入。所以只有
 * Telepy 自己的按鈕按下去的那一次才自動開始：按鈕在同一個瀏覽器的 localStorage 留一筆（哪條通道、哪個網址、什麼時候），
 * 新開的那一頁拿走它；別的網站寫不到這裡的 localStorage，所以外來的連結沒有這筆，頁面就先問。
 * 純函式 + 可以換掉的儲存空間與時鐘（測試用）。
 *
 * A one-time mark for "browser page ↗". The terminal page's address may carry `browserUrl`, which starts the remote
 * browser on that page; but anyone can write an address — a link from someone else would start a remote browser
 * without asking and load their page from your device's place in the network. So only a click on Telepy's own
 * button starts by itself: the button leaves an entry in this browser's localStorage (which tunnel, which address,
 * when) and the page it opens takes it. No other site can write to this origin's localStorage, so a link from
 * outside has no entry and the page asks first. Pure, with the storage and the clock replaceable for tests.
 */

const KEY = "telepy.browserStartIntent";
/** 按下去到新頁面讀到之間最多隔多久。/ The longest gap between the click and the new page reading it. */
export const INTENT_TTL_MS = 60_000;
const MAX_ENTRIES = 8;

interface Intent {
    server: string;
    url: string;
    at: number;
}

export interface IntentStorage {
    getItem(key: string): string | null;
    setItem(key: string, value: string): void;
    removeItem(key: string): void;
}

function browserStorage(): IntentStorage | null {
    try {
        return typeof window === "undefined" ? null : window.localStorage;
    } catch {
        return null;
    }
}

function read(storage: IntentStorage, now: number): Intent[] {
    try {
        const raw = JSON.parse(storage.getItem(KEY) ?? "[]");
        if (!Array.isArray(raw)) return [];
        return raw.filter((e): e is Intent => !!e && typeof e.server === "string" && typeof e.url === "string" && typeof e.at === "number" && now - e.at >= 0 && now - e.at <= INTENT_TTL_MS);
    } catch {
        return [];
    }
}

function write(storage: IntentStorage, list: Intent[]): void {
    try {
        if (list.length === 0) storage.removeItem(KEY);
        else storage.setItem(KEY, JSON.stringify(list.slice(-MAX_ENTRIES)));
    } catch {
        // 存不了（隱私模式之類）：新的那一頁就會先問，不影響別的。/ Cannot store: the new page simply asks first.
    }
}

/** Telepy 自己的「瀏覽器頁」按鈕按下去時呼叫。/ Called when Telepy's own "browser page" button is clicked. */
export function rememberBrowserStart(serverId: string | number, url: string, storage: IntentStorage | null = browserStorage(), now: number = Date.now()): void {
    if (!storage || !url) return;
    write(storage, [...read(storage, now), { server: String(serverId), url, at: now }]);
}

// 同一次載入裡問第二次要得到同一個答案（React 開發模式會把初始化跑兩次）。/ The same answer within one page load.
const answered = new Map<string, boolean>();

/**
 * 這次帶 `browserUrl` 進來，是不是剛剛 Telepy 自己的按鈕要的？是的話拿走那一筆（只能用一次）。
 * Whether this `browserUrl` was just asked for by Telepy's own button; if so the entry is taken (one use).
 */
export function takeBrowserStart(serverId: string | number, url: string, storage: IntentStorage | null = browserStorage(), now: number = Date.now()): boolean {
    const id = `${serverId}\n${url}`;
    const before = storage === browserStorage() ? answered.get(id) : undefined;
    if (before !== undefined) return before;
    let ok = false;
    if (storage && url) {
        const list = read(storage, now);
        const i = list.findIndex((e) => e.server === String(serverId) && e.url === url);
        if (i >= 0) {
            list.splice(i, 1);
            ok = true;
        }
        write(storage, list);
    }
    if (storage === browserStorage()) answered.set(id, ok);
    return ok;
}
