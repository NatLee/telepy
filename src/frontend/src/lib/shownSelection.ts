/**
 * 「表單不送出畫面上沒有的東西」的純函式。表單握著一組選取（角色、群組、通道、帳號的 id），選項清單卻會變：別的管理員
 * 刪了一個角色、通道被收回分享、你在那條通道上不再是 Admin。清單重讀之後那個 id 還留在選取裡，畫面上卻沒有它——看不到
 * 就拿不掉，送出去伺服器又拒絕。所以選取永遠只留「現在還選得到的」，拿掉的要說是哪幾個（`hooks/useShownSelection`
 * + `components/ui/selection-gone`）。有測試。
 * Pure helpers for "a form never sends what it doesn't show". A form holds a selection (ids of roles, groups, tunnels,
 * accounts) while its options can change: another administrator deletes a role, a tunnel is unshared, you stop being
 * an Admin on it. After the options are re-read the id is still in the selection but not on the screen: what can't be
 * seen can't be removed, and the server refuses it. So a selection only ever holds what is offered right now, and what
 * was taken off is named (`hooks/useShownSelection` + `components/ui/selection-gone`). Tested.
 */

/** 一個選項：id 與畫面上叫它的名字。/ One option: its id and the name the screen calls it. */
export interface Offered<Id = number> {
    id: Id;
    name: string;
}

/** 從選取裡拿掉的一項；從來沒出現在選項裡的不知道名字。/ One item taken off; one never offered has no known name. */
export interface Gone<Id = number> {
    id: Id;
    name: string | null;
}

/** 選取分成現在還選得到的與選不到的，順序照原本的。/ The selection split into what is offered now and what is not, order kept. */
export function splitShown<Id>(picked: readonly Id[], offered: ReadonlySet<Id>): { shown: Id[]; gone: Id[] } {
    const shown: Id[] = [];
    const gone: Id[] = [];
    for (const id of picked) (offered.has(id) ? shown : gone).push(id);
    return { shown, gone };
}

/** 只留選得到的；沒有東西要拿掉時回傳原本那個陣列（state 不必更新）。/ Only what is offered; the same array when nothing goes. */
export function shownOnly<Id>(picked: readonly Id[], offered: Iterable<Id>): Id[] {
    const { shown, gone } = splitShown(picked, offered instanceof Set ? (offered as ReadonlySet<Id>) : new Set(offered));
    return gone.length === 0 ? (picked as Id[]) : shown;
}

/** 把新拿掉的接到已經說過的後面（同一個不重複說）。/ Append the newly gone to what was already reported, once each. */
export function addGone<Id>(before: readonly Gone<Id>[], ids: readonly Id[], names: ReadonlyMap<Id, string>): Gone<Id>[] {
    const seen = new Set(before.map((g) => g.id));
    const out = [...before];
    for (const id of ids) {
        if (seen.has(id)) continue;
        seen.add(id);
        out.push({ id, name: names.get(id) ?? null });
    }
    return out;
}

/** 提示要說的：叫得出名字的列出來，叫不出的只說幾個。/ What the notice says: the names it knows, and how many it doesn't. */
export function goneSummary(gone: readonly Gone<unknown>[]): { names: string[]; unnamed: number } {
    const names = gone.map((g) => g.name).filter((n): n is string => n !== null);
    return { names, unnamed: gone.length - names.length };
}
