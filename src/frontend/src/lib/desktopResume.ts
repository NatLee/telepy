/**
 * 瀏覽器和 Telepy 之間的連線斷了（手機鎖定、切 App、換網路）之後要不要自己接回；純邏輯，`desktopResume.test.ts`。
 * Whether to connect again by itself after the browser lost its connection to Telepy (a locked phone, another app, a
 * network change). Pure, tested in desktopResume.test.ts.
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
    /** 斷掉的是哪個桌面：表單換了目標就不接。/ Which desktop was lost: another target in the form is never connected to by itself. */
    target: string;
    tries: number;
}

export function resumeAfter(loss: { target: string; needsPassword: boolean; silentMs: number; upMs: number }, before: Resume | null): Resume | null {
    if (loss.needsPassword || loss.silentMs > RESUME_WITHIN_MS) return null;
    return { target: loss.target, tries: before && before.target === loss.target && loss.upMs < STEADY_MS ? before.tries : 0 };
}

/** 等多久後再試；null = 不試（換了目標、試完了，或失敗的原因再試也一樣）。/ How long until the next try; null = none (another target, out of tries, or a failure that trying again won't change). */
export function nextTry(resume: Resume | null, target: string, failure: DesktopFailure | null): number | null {
    if (!resume || resume.target !== target || !failure || !(failure.lost || WORTH_ANOTHER_TRY.includes(failure.key))) return null;
    return RESUME_DELAYS_MS[resume.tries] ?? null;
}
