/**
 * 這個站台對個人金鑰效期的規則（`GET /api/reverse/user/keys/limits`），給新增 / 續期的表單用。讀不到（網路、較舊的後端）=
 * null：表單當成沒有上限，伺服器仍會把關並回欄位錯誤。`reload` 在打開表單時再讀一次（管理員可能剛改了設定）。
 * The site's rule for a personal key's lifetime, for the add / renew forms. Unreadable (network, an older backend) =
 * null: the form assumes no limit and the server still checks, answering a field error. `reload` reads it again when a
 * form opens (an admin may just have changed the setting).
 */
import { useCallback, useEffect, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import type { KeyLimits } from "@/lib/keyExpiry";

export function useKeyLimits() {
    const [limits, setLimits] = useState<KeyLimits | null>(null);
    // 每次 `reload` 加一，重讀一次。/ Bumped by `reload` to read again.
    const [round, setRound] = useState(0);
    useEffect(() => {
        let cancelled = false;
        apiFetch("/api/reverse/user/keys/limits")
            .then(async (res) => ({ ok: res.ok, body: await readJson<KeyLimits>(res) }))
            .then(({ ok, body }) => {
                // 讀不到就保留上次讀到的。/ Unreadable: keep what was read last.
                if (!cancelled && ok && body && typeof body.max_days === "number") setLimits(body);
            })
            .catch(() => {});
        return () => {
            cancelled = true;
        };
    }, [round]);
    const reload = useCallback(() => setRound((n) => n + 1), []);
    return { limits, reload };
}
