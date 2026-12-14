"use client";

/**
 * 在元件裡讀金鑰來源的版本（`lib/sourceVersion.ts`）：寫入數與版本一變就重新 render。
 * Read the key-source version (`lib/sourceVersion.ts`) in a component: re-renders when writes or the version change.
 */
import { useMemo, useSyncExternalStore } from "react";
import { sourceStore, type SourceState } from "@/lib/sourceVersion";

const snapshot = () => {
    const s = sourceStore.get();
    return `${s.writes}:${s.version}`;
};

export function useSourceVersion(): SourceState {
    const raw = useSyncExternalStore(sourceStore.subscribe, snapshot, () => "0:0");
    return useMemo(() => {
        const [writes, version] = raw.split(":").map(Number);
        return { writes: writes ?? 0, version: version ?? 0 };
    }, [raw]);
}
