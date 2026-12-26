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
import { parseFallback, parseHeld, type Fallback, type Move } from "./fallback.ts";

type Translate = (key: TranslationKey, vars?: Record<string, string | number>) => string;
type Raw = Record<string, unknown>;

interface Moved extends Move {
    /** 經由哪個群組；這一筆說的就是群組時，是那個群組。/ Through which group; when the entry is about a group, that group. */
    group: string | null;
}

/** 清單上的一筆：一個人，或一個群組得到的（現在裡面不一定有人）。/ One entry: a person, or what a group is given (nobody may be in it now). */
interface Change {
    person: { id: number; username: string } | null;
    /** 改動說的就是他們，不是跟著變的。/ The change is about them; they don't just change along. */
    named: boolean;
    /** 馬上變的，和之後才變的。/ What changes at once, and what changes later. */
    moves: Moved[];
    /** 之後照哪個群組的。/ Which group they go by afterwards. */
    then: Fallback | null;
}

/** 變得一樣的人寫成一行。/ People who change alike, as one line. */
export interface ReachedLine extends Moved {
    people: string[];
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
    const [who, about, later] = [obj(raw.person), obj(raw.group), obj(raw.later)];
    const person = typeof who.id === "number" ? { id: who.id, username: text(who.username) ?? `#${who.id}` } : null;
    const itself = text(about.name);
    if (person === null && itself === null) return [];
    const from = text(later.from);
    const more = raw.more === true;
    // `later` 是第一次變多的時候，或（從來沒有變多）第一次不一樣的時候；有它，就不是馬上變多。/ `later` is the first moment with more,
    // or, if there never is more, the first that differs; with it, nothing is more at once.
    const until = more ? text(raw.until) : null;
    // 原本照哪個群組；原本什麼都沒有，就看之後的。/ The group they went by; with nothing before, the one afterwards.
    const moved = (before: unknown, after: unknown, rest: Pick<Move, "more" | "from" | "until">): Moved => ({ before: parseHeld(before), after: parseHeld(after), group: itself ?? text(obj(before ?? after).group), ...rest });
    const now = moved(raw.before, raw.after, { more: more && from === null, from: null, until: from === null ? until : null });
    const then = from === null ? [] : [moved(later.before, later.after, { more, from, until })];
    const differs = JSON.stringify(now.before) !== JSON.stringify(now.after);
    return [
        {
            person,
            named: raw.named === true,
            moves: differs || then.length === 0 ? [now, ...then] : then,
            then: parseFallback({ ...obj(raw.after), more }) ?? parseFallback({ ...obj(later.after), more, from }),
        },
    ];
}

/** 誰會變：你、點名的人、跟著變的人。變得一樣、經由同一個群組的寫成一行。/ Who changes: you, those it names, those who change along. People who change alike through one group are one line. */
export function alsoReached(changes: Change[], me: number | undefined): AlsoReached {
    const lines = (some: Change[]): ReachedLine[] => {
        const byKind = new Map<string, ReachedLine>();
        for (const { person, moves } of some) {
            for (const move of moves) {
                // 群組自己的一筆不跟裡面的人合在一起。/ A group's own entry is never merged with its people.
                const kind = JSON.stringify([person === null, move]);
                const line = byKind.get(kind) ?? { ...move, people: [] };
                if (person) line.people.push(person.username);
                byKind.set(kind, line);
            }
        }
        return [...byKind.values()];
    };
    const mine = (c: Change) => me !== undefined && c.person?.id === me;
    const rest = changes.filter((c) => !mine(c));
    return { you: changes.filter(mine).flatMap((c) => c.moves), named: lines(rest.filter((c) => c.named)), others: lines(rest.filter((c) => !c.named)) };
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

/**
 * 不再分享給一個群組：裡面有幾個人會完全進不來（你自己也算），和其他人之後還有什麼（照另一個群組的，或之後才沒有）。
 * No longer sharing with a group: how many of its people are locked out (yourself included), and what the rest have then (they
 * go by another group, or lose it only later).
 */
export function whoLoses(look: Look): { gone: number; rest: ReachedLine[] } {
    const out = (moves: Move[]) => moves.every((move) => move.from === null && move.after.permission === null);
    const gone = look.changes.filter((c) => c.named && c.person !== null && out(c.moves)).length;
    return { gone, rest: look.named.filter((line) => line.people.length > 0 && !out([line])) };
}

/** 這個人自己的分享結束之後照哪個群組（null = 就沒有了）。/ Which group this person goes by once their own share ends (null = nothing is left). */
export function goesBackTo(look: Look, person: number): Fallback | null {
    return look.changes.find((c) => c.person?.id === person)?.then ?? null;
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
