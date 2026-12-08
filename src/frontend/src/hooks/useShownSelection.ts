"use client";

/**
 * 選取跟著選項走：選項清單（重新）讀到之後，選取裡已經選不到的 id 會被拿掉，並記下是哪幾個（名字取自它還在清單上時），
 * 交給 `components/ui/selection-gone` 說出來。`options` 是 null = 還沒讀到，什麼都不動（空清單會把整組選取清掉）。
 * 規則與原因在 `lib/shownSelection`。
 * A selection follows its options: once the options are (re-)read, ids that are no longer offered leave the selection
 * and are remembered (named as they were while offered) for `components/ui/selection-gone` to say so. `options` null
 * = not read yet, nothing is touched (an empty list would otherwise clear the whole selection). The rule and its
 * reason are in `lib/shownSelection`.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { addGone, splitShown, type Gone, type Offered } from "@/lib/shownSelection";

export function useShownSelection<Id>(picked: readonly Id[], onChange: (shown: Id[]) => void, options: readonly Offered<Id>[] | null): { gone: Gone<Id>[]; forget: () => void } {
    const [gone, setGone] = useState<Gone<Id>[]>([]);
    // 看過的名字：選項消失之後還叫得出它。/ Names seen so far, so a vanished option can still be named.
    const names = useRef(new Map<Id, string>());
    const change = useRef(onChange);
    useEffect(() => {
        change.current = onChange;
    });

    useEffect(() => {
        if (!options) return;
        for (const o of options) names.current.set(o.id, o.name);
        const split = splitShown(picked, new Set(options.map((o) => o.id)));
        if (split.gone.length === 0) return;
        change.current(split.shown);
        setGone((before) => addGone(before, split.gone, names.current));
    }, [picked, options]);

    const forget = useCallback(() => setGone([]), []);
    return { gone, forget };
}
