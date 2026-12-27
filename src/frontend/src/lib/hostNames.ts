/**
 * 一段安裝指令會加到這台電腦的名稱（每個裝置 `Host` 一個），以及後端對其中哪幾個說「它在電腦上還有別的意思」
 * （`hosts[].also`，後端 `tunnel_names_refused::also`）。純函式，不碰 React。
 *
 * 為什麼要列出來：寫進 ssh config 的 `Host` 從此就是那台電腦上的一個字，`ssh <字>`、`scp <字>:`、`git@<字>` 都會到
 * 通道的裝置。名稱是通道的擁有者取的（分享給你的通道也一樣），所以複製指令之前要看得到會多出哪些字、可以先加前綴。
 * 後端只對確定的三種說話（讀成位址、`localhost`、管理員名單上的）；「這個名字在你的網路上是不是另一台機器」只有看的人
 * 知道，所以每個名稱都列。
 *
 * The names an install command adds on this computer (one per device `Host`), and which of them the backend says
 * already mean something else there (`hosts[].also`, the backend's `tunnel_names_refused::also`). Pure, no React.
 *
 * Why they are listed: a `Host` written into an ssh config is from then on a word on that computer; `ssh <word>`,
 * `scp <word>:` and `git@<word>` all reach the tunnel's device. The name was chosen by the tunnel's owner (a tunnel
 * shared with you too), so before a command is copied the words it adds must be in sight and a prefix one click
 * away. The backend speaks only of the three cases it can be sure of (read as an address, `localhost`, on the
 * administrators' list); whether a name is another machine on your network only the reader knows, hence every name
 * is listed.
 */

export const ALSO = ["address", "localhost", "listed"] as const;
export type Also = (typeof ALSO)[number];

/** 回應裡的一個 host（單台的 `hosts[]`、多台的 `tunnels[].hosts[]`）。/ A host of a response. */
export interface NamedHost {
    alias: string;
    username: string;
    /** 新一點的伺服器可能說這裡不認得的字：當成沒說。/ A newer server may say a word unknown here: read as nothing. */
    also?: string | null;
}

export interface WrittenName {
    alias: string;
    /** 登入的帳號（回應沒列這個別名時是空的）。/ The login account (empty when the response does not list the alias). */
    username: string;
    also: Also | null;
}

export function alsoOf(word: string | null | undefined): Also | null {
    return (ALSO as readonly string[]).includes(word ?? "") ? (word as Also) : null;
}

/**
 * 指令實際會寫的名稱：照裝置區塊的順序，一個別名一筆，配上回應對它說的話。以區塊為準（不是回應的清單）：沒通過檢查而
 * 被丟掉的區塊不會被寫，就不該列。
 * The names a command really writes: in the order of the device blocks, one per alias, with what the response says
 * of it. The blocks decide (not the response's list): a block dropped by the checks is not written, so not listed.
 */
export function writtenNames(aliases: readonly string[], hosts: readonly NamedHost[]): WrittenName[] {
    const said = new Map(hosts.map((h) => [h.alias, h]));
    const seen = new Set<string>();
    const out: WrittenName[] = [];
    for (const alias of aliases) {
        if (seen.has(alias)) continue;
        seen.add(alias);
        const h = said.get(alias);
        out.push({ alias, username: h?.username ?? "", also: alsoOf(h?.also) });
    }
    return out;
}

/** 有話要說的那幾個。/ The ones something is said about. */
export function marked(names: readonly WrittenName[]): WrittenName[] {
    return names.filter((n) => n.also !== null);
}

/**
 * 一列放不下全部時先列哪些：有話要說的全部（不能藏在「還有 N 個」後面），再照順序補到 `limit` 個；`rest` = 沒列出來的。
 * 全部只比 `limit` 多一個時就全列：「還有 1 個」佔的位置跟它自己一樣大。
 * Which to show when a row cannot hold them all: every marked one (never behind "N more"), then the others in order
 * up to `limit`; `rest` = how many are left out. One over the limit is shown whole: "1 more" takes the room the name
 * itself would.
 */
export function firstNames(names: readonly WrittenName[], limit: number): { shown: WrittenName[]; rest: number } {
    const flagged = marked(names);
    const room = names.length <= limit + 1 ? names.length : Math.max(limit, flagged.length);
    const plain = names.filter((n) => n.also === null).slice(0, Math.max(0, room - flagged.length));
    const shown = [...flagged, ...plain];
    return { shown, rest: names.length - shown.length };
}
