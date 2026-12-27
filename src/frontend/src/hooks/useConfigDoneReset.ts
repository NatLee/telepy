import { useEffect } from "react";
import { CONFIG_DONE_RESET } from "@/lib/configDone";

/**
 * 「加好了」的紀錄被清掉時（存了新的前綴，`clearConfigDone`）叫一聲：拿著這份紀錄的畫面把自己手上的也清掉。
 * Calls back when the "I've added it" record is cleared (a new prefix was saved, `clearConfigDone`), so a screen
 * that holds the record drops its own copy.
 */
export function useConfigDoneReset(onReset: () => void) {
    useEffect(() => {
        window.addEventListener(CONFIG_DONE_RESET, onReset);
        return () => window.removeEventListener(CONFIG_DONE_RESET, onReset);
    }, [onReset]);
}
