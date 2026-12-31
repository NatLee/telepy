"use client";

/**
 * 正在等伺服器做完的事，每個東西（一條通道、一台裝置）各一個（`lib/waits.ts`）。`start` 給 `longFetch` 要的 `told`，做完或
 * 失敗都要 `end`。換去看別的東西再回來，還沒做完的仍然看得到。
 * What the server is still working on, one for each thing (a tunnel, a device) (`lib/waits.ts`). `start` gives the
 * `told` that `longFetch` takes; `end` it whether it worked or not. After looking at something else and coming back, what
 * is not done yet is still there.
 */
import { useCallback, useRef, useState } from "react";
import type { LongOptions } from "@/lib/longFetch";
import { changed, type Waits } from "@/lib/waits";

export interface Started {
    told: Required<Pick<LongOptions, "onStep" | "onCut">>;
    end: () => void;
}

export interface WaitsOf<K> {
    waits: Waits<K>;
    start: (key: K) => Started;
}

export function useWaits<K>(): WaitsOf<K> {
    const [waits, setWaits] = useState<Waits<K>>(() => new Map());
    const runs = useRef(0);
    const start = useCallback((key: K): Started => {
        const run = ++runs.current;
        const tell = (to: Parameters<typeof changed>[3]) => setWaits((now) => changed(now, key, run, to));
        setWaits((now) => new Map(now).set(key, { run, since: Date.now(), step: null, cut: false }));
        return { told: { onStep: (step) => tell({ step }), onCut: () => tell({ cut: true }) }, end: () => tell(null) };
    }, []);
    return { waits, start };
}
