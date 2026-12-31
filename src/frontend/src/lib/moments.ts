/**
 * 伺服器說的每一刻：一個改動從現在起會怎樣（`steps`），和名單上的一列之後會怎麼變（`ahead`）。什麼時候變、那時有什麼，都是伺服器算的，這裡只排好要畫的；
 * 指令列讀的是同一種東西（`src/cli/src/cmd/share/moments.rs`）。純函式，`moments.test.ts`、`alsoReached.test.ts` 有測試。
 * Every moment the server tells of: what a change does from now on (`steps`), and how a row of the shared list changes later (`ahead`). When it changes and what is held then
 * is the server's to work out; here it is only put in order for the page. The command line reads the same (`src/cli/src/cmd/share/moments.rs`). Pure, tested.
 */
import { parseHeld, type Held } from "./fallback.ts";

const obj = (v: unknown): Record<string, unknown> => (v && typeof v === "object" ? (v as Record<string, unknown>) : {});
const text = (v: unknown): string | null => (typeof v === "string" && v !== "" ? v : null);

/** 一個改動的其中一刻：不改的話那時有什麼，改了那時有什麼。/ One moment of a change: what is held then without it, and with it. */
export interface Step {
    /** 從什麼時候起；null = 現在。/ Since when; null = now. */
    from: string | null;
    before: Held;
    after: Held;
    /** 那時候改了的比較多。/ With the change it is more, at that moment. */
    more: boolean;
}

/** 從什麼變成什麼：改和不改能做的不一樣的一段。/ From what to what: a stretch in which what can be done differs with the change and without it. */
export interface Move extends Step {
    /**
     * 到什麼時候為止：那之後兩邊又一樣，而且變的是改了的那一邊。本來到那時候也會沒有（或會有）的，不是這個改動給到那時候，就是 null。
     * Until when: after it the two are the same again, and it is the changed side that moved. What would have ended (or come) by then anyway isn't given until then by this change: null.
     */
    until: string | null;
}

/** 現在（或之後某一刻起）有的，到什麼時候為止都是這樣。/ Until when what is held now (or from some moment on) stays as it is. */
export interface Lasts {
    /** null = 一直是這樣。/ null = it stays that way. */
    until: string | null;
    /** 那之後變成別的，不是就沒有了。/ It turns into something else then, rather than there being nothing. */
    turns: boolean;
}

/** 名單上的一列之後的一次改變。/ One later change of a row of the shared list. */
export interface Turn {
    from: string;
    held: Held;
    /** 那時候經由哪個群組；null = 自己的，或什麼都沒有了。/ Through which group by then; null = their own, or nothing any more. */
    group: string | null;
    groupId: number | null;
}

/**
 * 一筆改動從現在起的每一刻，照伺服器寫的。沒有告訴你每一刻的（`steps` 是 null：你管不了那條通道，說的也不是你），就是說得出來的：現在（群組的預告只說一刻，寫著從什麼時候
 * 起），和代表其他全部的那一刻（`later`：第一次變多的時候，從來不會多就是第一次不一樣的時候）；多出來的到什麼時候為止（`until`），寫成兩邊又一樣的那一刻。
 * Every moment of a change from now on, as the server writes them. Where it doesn't tell you every one (`steps` is null: you don't manage that tunnel, nor is it about you) there
 * are those it does tell: now (a group's preview tells of one moment and says since when), and the one that stands for all the others (`later`: the first with more, or, if there
 * never is more, the first that differs); until when there is more (`until`) is written as the moment the two sides are the same again.
 */
export function stepsOf(raw: Record<string, unknown>): Record<string, unknown>[] {
    if (Array.isArray(raw.steps)) return raw.steps.map(obj);
    const [more, now] = [raw.more === true, { from: raw.from ?? null, before: raw.before, after: raw.after }];
    const told: Record<string, unknown>[] = raw.later ? [{ ...now, more: false }, { ...obj(raw.later), more }] : [{ ...now, more }];
    const left = told[told.length - 1].before;
    return text(raw.until) === null ? told : [...told, { from: raw.until, before: left, after: left, more: false }];
}

export function parseStep(raw: unknown): Step {
    const o = obj(raw);
    return { from: text(o.from), before: parseHeld(o.before), after: parseHeld(o.after), more: o.more === true };
}

const sameAccounts = (a: Held, b: Held) => a.everyAccount === b.everyAccount && [...a.accounts].sort().join("\n") === [...b.accounts].sort().join("\n");

/** 能做的一不一樣；經由哪個群組不算。/ Whether the same can be done; through which group makes no difference. */
export const same = (a: Held, b: Held) => a.permission === b.permission && sameAccounts(a, b);

/** 一個改動從現在起的每一刻 → 不一樣的那幾段，照先後；每一段就是它開始的那一刻，多了到什麼時候為止。/ Every moment of a change from now on → the stretches that differ, in turn; each is the moment it starts at, with until when. */
export function movesOf<S extends Step>(steps: S[]): (S & Move)[] {
    const moves: (S & Move)[] = [];
    // 最後那一段還沒結束。/ The last of them is still going on.
    let open = false;
    for (const step of steps) {
        const last = open ? moves.at(-1) : undefined;
        open = !same(step.before, step.after);
        // 看不出有什麼不同（只換了一個群組）：還是同一段。/ Nothing to see is different (only the group is another): still the same stretch.
        if (last && open && same(last.before, step.before) && same(last.after, step.after)) continue;
        if (last && !open && !same(last.after, step.after)) last.until = step.from;
        if (open) moves.push({ ...step, until: null });
    }
    return moves;
}

/** 其中一邊（改之前或改之後）在第 `i` 刻有的，到什麼時候為止。/ Until when one side (without the change, or with it) keeps what it has at moment `i`. */
export function lasts(steps: Step[], side: "before" | "after", i = 0): Lasts {
    const next = steps.slice(i + 1).find((step) => !same(step[side], steps[i][side]));
    return { until: next?.from ?? null, turns: next !== undefined && next[side].permission !== null };
}

/** 伺服器的 `ahead` → 型別；null = 沒有告訴你（管得了這條通道的人才看得到）。/ The server's `ahead` → typed; null = not told to you (only those who manage the tunnel see it). */
export function parseAhead(raw: unknown): Turn[] | null {
    if (!Array.isArray(raw)) return null;
    return raw.map(obj).flatMap(({ from, held }) => {
        const [at, { group, group_id: groupId }] = [text(from), obj(held)];
        return at === null ? [] : [{ from: at, held: parseHeld(held), group: text(group), groupId: typeof groupId === "number" ? groupId : null }];
    });
}

/** 名單上的一列從現在起的一站。/ A stop of a row of the shared list, from now on. */
export interface Stop {
    /** 從什麼時候起；null = 現在。/ Since when; null = now. */
    from: string | null;
    /** 帳號一律照名字排，每一站才比得了。/ Accounts by name, always, so the stops can be compared. */
    held: Held;
    /** 經由哪個群組；那一列自己寫著的不必再說，換過別的又回來才再說一次。/ Through which group; the one the row itself shows needn't be said, unless it comes back after another. */
    group: string | null;
    /** 哪些跟上一站不一樣；第一站沒有上一站，有什麼都算。/ What is another than at the stop before; the first has none before it, so all that is held counts. */
    news: { permission: boolean; accounts: boolean; group: boolean };
}

/**
 * 一列從現在起的每一站：現在，和之後的每一次改變。`until` = 那一列自己寫著的期限：之後只有「到那時什麼都沒有了」的話，不必再畫一次，就是空的。`groupId` = 那一列寫著
 * 經由哪個群組。
 * Every stop of a row from now on: now, and each later change. `until` = the end the row itself shows: when all that comes is that nothing is left by then, it needn't be drawn
 * as well, and there are none. `groupId` = the group the row says it comes through.
 */
export function stopsOf(row: { now: Held; until: string | null; groupId: number | null }, turns: Turn[]): Stop[] {
    const end = row.until === null ? null : Date.parse(row.until);
    if (turns.every((turn) => turn.held.permission === null && Date.parse(turn.from) === end)) return [];
    const all = [{ from: null, held: row.now, group: null, groupId: row.groupId }, ...turns];
    return all.map(({ from, held, group, groupId }, i) => {
        const was = i === 0 ? null : all[i - 1];
        const news = was === null
            ? { permission: true, accounts: true, group: false }
            : { permission: was.held.permission !== held.permission, accounts: !sameAccounts(was.held, held), group: was.groupId !== groupId };
        return { from, held: { ...held, accounts: [...held.accounts].sort() }, group: news.group || groupId !== row.groupId ? group : null, news };
    });
}
