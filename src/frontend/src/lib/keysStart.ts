/**
 * 金鑰頁「開始使用」的純函式：三步——① 加入金鑰 → ② 放到裝置 → ③ 從電腦連線——各自做完了沒（從頁面本來就有的資料
 * 判斷：金鑰數、哪些金鑰在裝置清單上、有沒有哪把被用過）、現在該做哪一步，以及整條要不要顯示。
 * 有金鑰、而且至少放到一台裝置或用它連過線，就不再顯示：那個人已經知道怎麼用，頁面留給清單。
 * `keysStart.test.ts` 有測試。
 * The pure half of the Keys page's "getting started": three steps — ① add a key → ② put it on devices → ③ connect
 * from your computer — whether each is done (from data the page already has: the keys, which of them are on device
 * lists, whether any was ever used), which one is next, and whether the path shows at all. With a key that is on at
 * least one device, or that was used to connect, it no longer shows: that person knows the way, and the page belongs
 * to the list.
 */
import type { StepState } from "./stepTabs.ts";

export type StartStep = "add" | "place" | "connect";

export interface StartFacts {
    /** 我的金鑰數。/ How many keys I have. */
    keys: number;
    /** 在至少一台裝置清單上的金鑰數。/ Keys that are on at least one device's list. */
    placedKeys: number;
    /** 清單上有我金鑰的裝置數。/ Devices whose list has a key of mine. */
    placedDevices: number;
    /** 我能用的裝置數。/ Devices I can use. */
    devices: number;
    /** 最近一次用金鑰連線的時間（沒用過 = null）。/ When a key was last used to connect (never = null). */
    lastUsedAt: string | null;
}

interface KeyLike {
    id: number;
    last_used_at: string | null;
}

interface DeviceLike {
    keys: { user_key_id: number }[];
}

export function startFacts(keys: KeyLike[], devices: DeviceLike[]): StartFacts {
    const mine = new Set(keys.map((k) => k.id));
    const placed = new Set<number>();
    let placedDevices = 0;
    for (const d of devices) {
        const here = d.keys.filter((k) => mine.has(k.user_key_id));
        if (here.length > 0) placedDevices++;
        for (const k of here) placed.add(k.user_key_id);
    }
    const used = keys.map((k) => k.last_used_at).filter((v): v is string => !!v).sort();
    return { keys: keys.length, placedKeys: placed.size, placedDevices, devices: devices.length, lastUsedAt: used.at(-1) ?? null };
}

export const START_STEPS: StartStep[] = ["add", "place", "connect"];

export function stepDone(step: StartStep, f: StartFacts): boolean {
    if (step === "add") return f.keys > 0;
    if (step === "place") return f.placedKeys > 0;
    return f.lastUsedAt !== null;
}

/** 現在該做的那一步：第一個還沒做完的（都做完 = null）。/ The step to do now: the first unfinished one (none left = null). */
export function nextStart(f: StartFacts): StartStep | null {
    return START_STEPS.find((s) => !stepDone(s, f)) ?? null;
}

/**
 * 要不要顯示整條：沒有金鑰，或有金鑰但既沒放到任何裝置、也從沒用它連過線。
 * 用過就算會了——有人是自己把公鑰寫進裝置的 authorized_keys，從不靠 Telepy 放，不該一直看到這條。
 * Whether the path shows: no key yet, or keys that are on no device and were never used to connect. Having connected
 * counts as knowing the way — some people write their key into a device's authorized_keys themselves and never place
 * it through Telepy; they should not see this forever.
 */
export function showStart(f: StartFacts): boolean {
    return f.keys === 0 || (f.placedKeys === 0 && f.lastUsedAt === null);
}

/** 步驟列上每一步的狀態。/ Each step's state on the step bar. */
export function startStates(f: StartFacts): Record<StartStep, StepState> {
    return { add: stepDone("add", f) ? "done" : "todo", place: stepDone("place", f) ? "done" : "todo", connect: stepDone("connect", f) ? "done" : "todo" };
}
