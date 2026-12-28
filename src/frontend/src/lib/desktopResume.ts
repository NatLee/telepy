/**
 * 瀏覽器和 Telepy 之間的連線斷了（手機鎖定、切 App、換網路）之後要不要自己接回；純邏輯，`desktopResume.test.ts`。
 * 接回的是「當初那一次連線」：同一個目標、同一筆存好的登入（`origin`，按下連線時記的），不是表單現在填的東西。
 * Whether to connect again by itself after the browser lost its connection to Telepy (a locked phone, another app, a
 * network change). Pure, tested in desktopResume.test.ts. What comes back is the connection that was lost: its target
 * and its saved login (`origin`, taken when Connect was pressed), never whatever the form holds by now.
 */
import type { DesktopFailure } from "./desktop.ts";

/** 每次再試之前等多久：剛解鎖時網路常常還沒好。/ The wait before each try: right after unlocking the network is often not up yet. */
export const RESUME_DELAYS_MS = [300, 2000, 5000, 10000] as const;
/** 斷了比這久就不自己接回（隔夜打開筆電時，不該突然跳出遠端桌面）。/ Gone longer than this: a laptop opened the next morning should not bring up a remote desktop by itself. */
export const RESUME_WITHIN_MS = 15 * 60_000;
/** 連上之後撐過這麼久才算穩，次數重新算；不然一直斷的網路會接個沒完。/ Up this long counts as steady and starts the tries over; otherwise a line that keeps dropping would go on for ever. */
export const STEADY_MS = 30_000;
/** 名額滿也再試：佔著的可能就是剛斷的那一條，後端還在收。/ A full site too: the slot may still be held by the very connection that was lost. */
const WORTH_ANOTHER_TRY: readonly string[] = ["desktop.err.network", "desktop.err.busy"];

export interface Resume {
    origin: string;
    tries: number;
    /** 過了這一刻就不接。/ Not after this moment. */
    until: number;
}

/** 一次連線的身分；沒有存好的登入 = null，不能自己接回（手打的密碼不留，沒填的也不猜）。/ What a connection is; null without a saved login: a typed password is not kept, and none is guessed. */
export function originOf(c: { protocol: string; tunnelId?: number; hostId?: number | null; account: string; port: string; loginId: number | null }): string | null {
    return c.loginId === null ? null : JSON.stringify([c.protocol, c.tunnelId, c.hostId ?? null, c.account, c.port, c.loginId]);
}

/** `heardAt` 是最後一次收到東西的時間：睡著的頁面醒來才知道斷線。/ `heardAt` is when something last arrived: a sleeping page hears of the loss only when it wakes. */
export function resumeAfter(loss: { origin: string | null; heardAt: number; upSince: number }, before: Resume | null): Resume | null {
    if (loss.origin === null) return null;
    const again = before?.origin === loss.origin && loss.heardAt - loss.upSince < STEADY_MS;
    return { origin: loss.origin, tries: again ? before.tries : 0, until: loss.heardAt + RESUME_WITHIN_MS };
}

/** 等多久後再試；null = 不試（表單換了內容、試完了，或失敗的原因再試也一樣）。/ How long until the next try; null = none (the form says something else, out of tries, or a failure that trying again won't change). */
export function nextTry(resume: Resume | null, origin: string | null, failure: DesktopFailure | null): number | null {
    if (!resume || resume.origin !== origin || !failure || !(failure.lost || WORTH_ANOTHER_TRY.includes(failure.key))) return null;
    return RESUME_DELAYS_MS[resume.tries] ?? null;
}
