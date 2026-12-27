import { useSyncExternalStore } from "react";
import { prefixStore } from "@/lib/aliasPrefix";

const SERVER = { version: 0, noted: 0, saved: null };

/**
 * 前綴在這一頁開著的期間怎麼變過（`lib/aliasPrefix.ts`）：`version` 每存一次加一（拿著設定的地方放進重讀的條件），
 * `noted` 是提醒收起來時的版本。
 * How the prefix changed while this page is open (`lib/aliasPrefix.ts`): `version` goes up with every save (a holder
 * of a config puts it among what makes it read again), `noted` is the version at which the note was put away.
 */
export function useAliasPrefixHistory() {
    return useSyncExternalStore(prefixStore.subscribe, prefixStore.get, () => SERVER);
}
