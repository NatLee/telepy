/**
 * 改一個分享之前先問伺服器會怎樣（同一個請求加 `dry_run=true`，回 `AccessChanges`）：除了點名的人，還有誰會跟著變、你自己
 * 會不會變、哪些通道 token 會失效。會跟著變的，多半是點名的人建的群組裡的人：那個群組只有在建立的人還管理通道時才算數。
 * 純函式，`alsoReached.test.ts` 有測試；問和做在 `lib/shareChange.ts`。
 * What the server says a change of a share would do, asked before it is made (the same request with `dry_run=true`, answered
 * with `AccessChanges`): who changes along with the ones it names, whether you do, and which tunnel tokens end. Those who
 * change along are mostly in a group the named person made: it counts only while its maker manages the tunnel. Pure,
 * tested; the asking and the doing are in `lib/shareChange.ts`.
 */
import type { TranslationKey } from "@/locales/en";
import { parseFallback, type Fallback, type Held } from "./fallback.ts";
import { lasts, movesOf, parseStep, same, stepsOf, type Lasts, type Move, type Step } from "./moments.ts";

type Translate = (key: TranslationKey, vars?: Record<string, string | number>) => string;
type Raw = Record<string, unknown>;

/** 從現在起的其中一刻，和那時的存取是哪個群組給的。/ One moment from now on, and which group gives the access then. */
interface Moment extends Step {
    /** 經由哪個群組；這一筆說的就是群組時，是那個群組。/ Through which group; when the entry is about a group, that group. */
    group: string | null;
    /** 改了之後照哪個群組的；null = 不是群組給的，或什麼都沒有。/ With the change, the group they go by; null = no group gives it, or there is nothing. */
    by: Fallback | null;
    /** 不改的話那時有的那一份，寫著到什麼時候。/ The end written on what they hold then without the change. */
    ends: string | null;
}

/** 讓一個人進得來的一個群組。/ A group that lets somebody in. */
export interface WayIn {
    id: number | null;
    name: string;
    /** 建立它的人，也就是能把人移出去的人；null = 管理員維護的。/ Who made it, so who can take people out of it; null = admins keep it. */
    owner: string | null;
}

/** 清單上的一筆：一個人，或一個群組得到的（現在裡面不一定有人）。/ One entry: a person, or what a group is given (nobody may be in it now). */
interface Change {
    person: { id: number; username: string } | null;
    /** 改動說的就是他們，不是跟著變的。/ The change is about them; they don't just change along. */
    named: boolean;
    /** 從現在起的每一刻，第一個是現在；`moves` = 裡面不一樣的那幾段。/ Every moment from now on, the first is now; `moves` = the stretches of it that differ. */
    moments: Moment[];
    moves: (Moment & Move)[];
    /** 改了之後，會讓這個人進來的每一個群組；伺服器沒說 = 空的。/ With the change, every group that lets this person in; empty where the server doesn't tell. */
    via: WayIn[];
}

/** 變得一樣的人寫成一行；`moves` = 從現在起的每一次改變。/ People who change alike, as one line; `moves` = every change from now on. */
export interface ReachedLine {
    people: string[];
    /** 經由哪個群組；說的就是群組時，是那個群組。/ Through which group; when it is about a group, that group. */
    group: string | null;
    moves: Move[];
}

/** 一個人自己的分享結束之後，改照群組的。/ Once somebody's own share ends, they go by a group. */
export interface GoesBack {
    /** 現在有什麼、到什麼時候。/ What they have now, and until when. */
    now: Held & Lasts;
    /** 照哪個群組、有什麼、到什麼時候；`more` = 比現在多。/ The group they go by, what it gives, and until when; `more` = more than now. */
    then: Fallback & Lasts;
    /** 「現在 → 之後」看不出來的：之後每一段跟不取消不一樣的，和那時照哪個群組。/ What "now → afterwards" can't show: every later stretch that differs from not stopping it, and the group they go by then. */
    later: (Move & { group: string | null })[];
    /** 讓對方進得來的每一個群組，照著的那個在最前面：要完全擋在外面，每一個都得處理。/ Every group that lets them in, the one they go by first: keeping them out altogether takes every one. */
    groups: WayIn[];
    /** 有一刻群組給的比不改多。改晚期限時多出來的是自己的分享，不算。/ At some moment what the groups give is more than without the change. Where an end is made later, what is more comes from their own share, and doesn't count. */
    more: boolean;
}

export interface AlsoReached {
    /** 你自己；就算你在改動說的那個群組裡也算，因為這裡不能點自己。/ Yourself, also as one of a group the change is about: nobody can pick themselves here. */
    you: Move[];
    named: ReachedLine[];
    others: ReachedLine[];
}

export interface EndingToken {
    id: number;
    name: string;
    madeBy: string;
}

export interface Look extends AlsoReached {
    /** 這份清單的識別碼，做的時候帶回去。/ This list's mark, sent along when the change is made. */
    seen: string;
    changes: Change[];
    /** 會跟著失效的通道 token。/ The tunnel tokens that end with it. */
    tokens: EndingToken[];
    /** 問了也一樣會被擋下來。/ It would be refused, whatever the answer to the question. */
    blocked: boolean;
}

/**
 * 這幾種拒絕，問完就不是拒絕了：確認是本人、知道之後照群組的會更多、重新勾要留下哪些 token（勾著的留不住了：不能當作沒勾，把它收掉）。
 * Refusals that asking settles: confirming it is you, knowing that the group then gives more, and ticking again which tokens
 * stay (one that was ticked can't be kept any more: it must not end as if it hadn't been).
 */
const SETTLED_BY_ASKING: unknown[] = ["step_up_required", "back_to_group", "cannot_keep"];

const obj = (v: unknown): Raw => (v && typeof v === "object" && !Array.isArray(v) ? (v as Raw) : {});
const text = (v: unknown): string | null => (typeof v === "string" && v !== "" ? v : null);
const list = (v: unknown): Raw[] => (Array.isArray(v) ? v.map(obj) : []);

function parseChange(raw: Raw): Change[] {
    const [who, about] = [obj(raw.person), obj(raw.group)];
    const person = typeof who.id === "number" ? { id: who.id, username: text(who.username) ?? `#${who.id}` } : null;
    const itself = text(about.name);
    if (person === null && itself === null) return [];
    const steps = stepsOf(raw);
    // 原本照哪個群組；原本什麼都沒有，就看之後的。/ The group they went by; with nothing before, the one afterwards.
    const moments = steps.map((step): Moment => ({ ...parseStep(step), group: itself ?? text(obj(step.before ?? step.after).group), by: parseFallback({ ...obj(step.after), more: step.more, from: step.from }), ends: text(obj(step.before).expires_at) }));
    const via = list(raw.via_groups).flatMap((g) => (typeof g.id === "number" && text(g.name) ? [{ id: g.id, name: String(g.name), owner: text(g.owner) }] : []));
    return [{ person, named: raw.named === true, moments, moves: movesOf(moments), via }];
}

/** 畫一行要的那幾格。/ What a line is drawn from. */
const plain = ({ from, before, after, more, until }: Move): Move => ({ from, before, after, more, until });

/** 誰會變：你、點名的人、跟著變的人。變得一樣、經由同一個群組的寫成一行；一個人經由兩個群組的，各是一行。/ Who changes: you, those it names, those who change along. People who change alike through one group are one line; what one person has through two groups is a line for each. */
export function alsoReached(changes: Change[], me: number | undefined): AlsoReached {
    const lines = (some: Change[]): ReachedLine[] => {
        const byKind = new Map<string, ReachedLine>();
        for (const { person, moves } of some) {
            for (const group of new Set(moves.map((move) => move.group))) {
                const through = moves.filter((move) => move.group === group).map(plain);
                // 群組自己的一筆不跟裡面的人合在一起。/ A group's own entry is never merged with its people.
                const kind = JSON.stringify([person === null, group, through]);
                const line = byKind.get(kind) ?? { people: [], group, moves: through };
                if (person) line.people.push(person.username);
                byKind.set(kind, line);
            }
        }
        return [...byKind.values()];
    };
    const mine = (c: Change) => me !== undefined && c.person?.id === me;
    const rest = changes.filter((c) => !mine(c));
    return { you: changes.filter(mine).flatMap((c) => c.moves.map(plain)), named: lines(rest.filter((c) => c.named)), others: lines(rest.filter((c) => !c.named)) };
}

/** 伺服器的回答（`dry_run`，或 409 `share_changed`）→ 型別；不是這種清單 = null。/ The server's answer (`dry_run`, or 409 `share_changed`) → typed; null when it is no such list. */
export function parseLook(raw: unknown, me: number | undefined): Look | null {
    const o = obj(raw);
    const seen = text(o.seen);
    if (seen === null || !Array.isArray(o.changes)) return null;
    const changes = list(o.changes).flatMap(parseChange);
    const tokens = list(o.tokens).flatMap((k) => (typeof k.id === "number" && text(k.name) ? [{ id: k.id, name: String(k.name), madeBy: text(k.made_by) ?? "?" }] : []));
    return { seen, changes, tokens, blocked: o.refused != null && !SETTLED_BY_ASKING.includes(obj(o.refused).code), ...alsoReached(changes, me) };
}

/** 做之前要不要先問：會動到別人、你自己、或通道 token，或本來就一定要問（`anyway`）。反正會被擋下來的不問，讓它自己說為什麼。
 * Whether to ask before doing it: it hits somebody else, yourself or a tunnel token, or it is asked about `anyway`. What would be refused all the same is not asked about; the refusal says why. */
export function worthAsking(look: Look, anyway: boolean): boolean {
    return !look.blocked && (anyway || look.you.length + look.others.length + look.tokens.length > 0);
}

/** 只會多、沒有通道 token 失效：不是危險的動作。/ It only gives and no tunnel token ends: not a dangerous step. */
export function onlyGives(look: Look): boolean {
    return look.tokens.length === 0 && [...look.you, ...[...look.named, ...look.others].flatMap((line) => line.moves)].every((move) => move.more);
}

/** 你自己會因為這個改動而管不了這條通道，也就改不回來了。/ This change is what makes you no longer manage the tunnel, so you couldn't change it back. */
export function handsOver(look: Look): boolean {
    return look.you.some((move) => move.before.permission === "admin" && move.after.permission !== "admin");
}

/**
 * 不再分享給一個群組：裡面有幾個人馬上就進不來（你自己也算）；`nobody` = 不管是誰、什麼時候，都沒有人會進不來；和人數說不完的：
 * 照另一個群組的、之後才沒有的、過一陣子又進得來的。
 * No longer sharing with a group: how many of its people are locked out at once (yourself included); `nobody` = no one at all ever
 * is; and what a number doesn't tell: who goes by another group, who loses it only later, who gets in again after a while.
 */
export function whoLoses(look: Look): { gone: number; nobody: boolean; rest: ReachedLine[] } {
    const locked = look.changes.filter((c) => c.named && c.person !== null && c.moves[0]?.from === null && c.moves[0].after.permission === null);
    const forGood = locked.filter((c) => c.moves.every((move) => move.after.permission === null && move.until === null)).map((c) => c.person?.username);
    const nobody = look.changes.every((c) => c.person === null || c.moves.every((move) => move.after.permission !== null));
    return { gone: locked.length, nobody, rest: look.named.filter((line) => line.people.some((name) => !forGood.includes(name))) };
}

/** 這個人自己的分享結束之後照群組的什麼（null = 就沒有了）。/ What this person goes by once their own share ends (null = nothing is left). */
export function goesBackTo(look: Look, person: number): GoesBack | null {
    const change = look.changes.find((c) => c.person?.id === person);
    const given = change ? change.moments.findIndex((moment) => moment.by !== null) : -1;
    const then = change?.moments[given];
    if (!change || !then?.by) return null;
    const [{ before, ends }, turn] = [change.moments[0], lasts(change.moments, "before")];
    // 群組給的一樣的話，能做的不會變，可是「自己的分享」就到它的期限。/ Where the group gives the same, nothing changes in what they can do, yet their own share is over at its end.
    const own: Lasts = ends !== null && (turn.until === null || Date.parse(ends) < Date.parse(turn.until)) ? { until: ends, turns: false } : turn;
    const gives = lasts(change.moments, "after", given);
    // 「現在 → 之後」畫的就是這一次改變：標記在「之後」那一格，下面不再說一次。/ "Now → afterwards" draws this very change: the mark goes on the "afterwards" card, and no line says it again.
    const drawn = change.moves.find((move) => move.from === then.from && same(move.before, before));
    // 每一刻只寫著給最多的那個群組；其他的要靠伺服器說。/ A moment names only the group that gives the most; the others are the server's to tell.
    const [first, ...rest] = [then.by, ...change.moments.flatMap(({ by }) => by ?? [])].map((by): WayIn => ({ id: by.groupId, name: by.group, owner: by.owner }));
    const groups = new Map([first, ...change.via, ...rest].map((group) => [group.id, group]));
    return {
        now: { ...before, ...own },
        // 沒有列出每一刻的，到什麼時候寫在群組給的那一份裡。/ Where the moments aren't listed, until when is written on what the group gives.
        then: { ...then.by, more: then.more && (then.from === null || drawn !== undefined), ...gives, until: gives.until ?? then.by.expiresAt },
        later: change.moves.filter((move) => move.from !== null && move !== drawn).map((move) => ({ ...plain(move), group: move.by?.group ?? null })),
        groups: [...groups.values()],
        more: change.moments.some((moment) => moment.more && moment.by !== null),
    };
}

/** 這一行說的是誰：「erin（經由群組 night）」「群組 night 的 7 個人」。/ Who a line is about: "erin, through night", "7 people in night". */
export function whoText({ people, group }: Pick<ReachedLine, "people" | "group">, t: Translate): string {
    if (people.length === 0) return t("share.also.group", { group: group ?? "" });
    if (people.length === 1) return group === null ? people[0] : t("share.also.person", { name: people[0], group });
    return group === null ? t("share.also.several", { count: people.length }) : t("share.also.people", { count: people.length, group });
}

/** 網址後面加上 `dry_run=true` 或 `seen=…`，原本有參數也可以。/ Add `dry_run=true` or `seen=…` to an address that may have a query already. */
export function withQuery(path: string, extra: string): string {
    return `${path}${path.includes("?") ? "&" : "?"}${extra}`;
}
