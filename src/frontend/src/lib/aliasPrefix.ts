/**
 * 裝置別名前綴（個人設定 `ssh_alias_prefix`）：存、以及這一頁開著的期間它變過沒有。
 *
 * 前綴一改，這個人每個裝置別名都變了，所以要讓整頁知道（不只是按下儲存的那個對話框）：
 * - **版本**（`version`）：每存成功一次加一。畫面上拿著設定的地方（兩個 SSH 設定對話框、指令頁、通道頁的連線分頁、
 *   建立精靈）都跟著它重讀，不然對話框後面的那一頁還在給舊名稱的指令。
 * - **存了什麼**（`saved`）：安裝元件拿它跟手上那份設定的前綴比，不一樣（新的設定在路上，或沒讀到）就先擱著，
 *   不讓人複製舊名稱的指令（`SshConfigInstall` 的 `stale`）。這是從資料推出來的，不是元件自己記的：收起再展開（重新
 *   掛載）也還是擱著。存之後讀到的設定會回報伺服器上真正的前綴（`reportPrefix`），所以別的分頁又改了一次也不會卡住。
 * - **提醒過沒有**（`noted`）：改過前綴之後，安裝元件會提醒「舊名稱還在你的電腦上」並給移除的指令；按了「沒有加過」
 *   就記下當時的版本，下次改前綴才再提醒。只是提醒要不要出現：移除的指令本身不靠這裡（它照區塊的身分找，隨時都在
 *   「之後要更新或移除」裡），所以在一個對話框按掉，不會讓另一台裝置少了該有的指令。
 *
 * The device alias prefix (personal setting `ssh_alias_prefix`): saving it, and whether it changed while this page is
 * open.
 *
 * A changed prefix changes every device alias of this person, so the whole page must know (not only the dialog whose
 * Save was pressed):
 * - **a version** (`version`), one more with every successful save. Whatever on screen holds a config (both SSH
 *   config dialogs, the Commands page, a tunnel's Connect tab, the create wizard) reads it again with it; else the
 *   page behind a dialog would go on handing out the command with the old names.
 * - **what was saved** (`saved`): the installer compares it with the prefix of the config in hand, and while they
 *   differ (the new config is on its way, or did not arrive) it is set aside, so the command with the old names cannot
 *   be copied (`stale` in `SshConfigInstall`). Derived from data, not remembered by the component: folded and opened
 *   again (a remount) it is still set aside. A config read after the save reports the server's real prefix
 *   (`reportPrefix`), so a second change from another tab does not leave it stuck.
 * - **whether it was pointed out** (`noted`): after a change the installer points out that the old names are still on
 *   the computer and gives the command that removes them; "Never added them" notes the version of that moment, and
 *   the next change points it out again. This decides only whether the note shows: the command itself does not rest
 *   on it (it goes by a block's identity and is always under "Update or remove later"), so putting the note away in
 *   one dialog never costs another device its command.
 */
import { apiFetch } from "./api";
import { clearConfigDone } from "./configDone";

interface PrefixState {
    version: number;
    noted: number;
    /** 這一頁最後存的前綴（還沒存過 = null）。/ The prefix this page saved last (null = none yet). */
    saved: string | null;
}
let state: PrefixState = { version: 0, noted: 0, saved: null };
const listeners = new Set<() => void>();
function set(next: PrefixState) {
    state = next;
    for (const l of [...listeners]) l();
}

export const prefixStore = {
    subscribe(listener: () => void): () => void {
        listeners.add(listener);
        return () => {
            listeners.delete(listener);
        };
    },
    get: (): PrefixState => state,
};

/**
 * 再讀一次（存了前綴之後，新的設定沒讀到）：版本加一，拿著設定的地方都重讀。
 * Read again (after a saved prefix the new config did not arrive): the version goes up and every holder reads again.
 */
export function rereadConfigs(): void {
    set({ ...state, version: state.version + 1, noted: state.noted + 1 });
}

/**
 * 在版本 `version` 底下讀到的設定說伺服器上的前綴是 `value`：那就是現在的事實（別的分頁可能剛改過），之後拿它來比。
 * 比這一版舊的回答不算（存之前就出發的請求）。
 * A config read under `version` says the server's prefix is `value`: that is the truth now (another tab may have
 * changed it since), and what is compared with from here on. An answer from an older version does not count (a
 * request that left before the save).
 */
export function reportPrefix(version: number, value: string): void {
    if (version === state.version && state.saved !== null && state.saved !== value) set({ ...state, saved: value });
}

/** 「沒有加過」：這次改前綴的提醒收起來。/ "Never added them": the note about this change is put away. */
export function dismissPrefixNote(): void {
    if (state.noted !== state.version) set({ ...state, noted: state.version });
}

/**
 * 存前綴；回錯誤訊息（後端的欄位錯誤）或 null。成功時：之前勾的「加好了」不再成立（每個別名都變了），版本加一。
 * Saves the prefix; returns the error (the backend's field error) or null. On success the earlier "I've added it"
 * ticks no longer hold (every alias changed) and the version goes up.
 */
export async function saveAliasPrefix(prefix: string, fallbackError: string): Promise<string | null> {
    try {
        const res = await apiFetch("/api/user/settings", { method: "POST", body: JSON.stringify({ ssh_alias_prefix: prefix }) });
        if (res.ok) {
            clearConfigDone();
            set({ ...state, version: state.version + 1, saved: prefix });
            return null;
        }
        const body = await res.json().catch(() => null);
        const field = body?.ssh_alias_prefix;
        return (Array.isArray(field) ? field[0] : null) ?? fallbackError;
    } catch {
        return fallbackError;
    }
}

/** 別名去掉前綴（給預覽用的裝置名稱）。/ An alias without the prefix (the preview's device name). */
export function withoutPrefix(alias: string | undefined, prefix: string): string {
    if (!alias) return "pi";
    return prefix && alias.startsWith(prefix) ? alias.slice(prefix.length) : alias;
}
