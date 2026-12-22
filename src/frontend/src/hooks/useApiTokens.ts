/**
 * 個人 API token：列出 / 建立（帳號有第二因素時先再驗證一次）/ 撤銷。`userId` = 管理員看別人的（只能列出與撤銷）。
 * Personal API tokens: list / create (re-authenticating first once the account has a factor) / revoke.
 * With `userId` an admin manages someone else's (list and revoke only).
 * 清單照答案的順序（`useOrderedList`，#734）：建立與撤銷的答案是「怎麼改那一把」，跟讀取一起排順序，新 token 不會不見或
 * 出現兩次；建立時的一次性密鑰只交給建立視窗，不在清單裡。/ The list applies answers in order (`useOrderedList`, #734):
 * creating and revoking answer with a change to that token, ordered with the reads, so a new token neither vanishes
 * nor shows twice; the one-time secret goes only to the create dialog.
 */
import { useCallback, useEffect } from "react";
import { apiFetch } from "@/lib/api";
import { useOrderedList } from "@/hooks/useOrderedList";
import { useReauth } from "@/hooks/useReauth";
import { needsReauth } from "@/lib/mfa";
import { sortTokens, type ApiToken } from "@/lib/apiTokens";
import { patchById, upsertById } from "@/lib/listItems";

export interface NewTokenBody {
    name: string;
    scopes: string[];
    tunnel_ids: number[] | null;
    expires_at: string;
    /** 只有勾了 proxy:use 才送；null = 不限。/ Sent only with proxy:use; null = anywhere. */
    proxy_destinations?: string[] | null;
    /** 危險的 scope 再點名一次（`DANGER_SCOPES`）。/ The danger scopes, named once more. */
    confirm?: string[];
}

export type CreateResult = { ok: true; token: ApiToken; secret: string } | { ok: false; errors: Record<string, string>; message?: string } | { ok: false; cancelled: true };

async function readJson(res: Response): Promise<unknown> {
    try {
        return await res.json();
    } catch {
        return null;
    }
}

/** `{field: [msg]}` → `{field: msg}`。/ DRF field errors flattened. */
function fieldErrors(body: unknown): Record<string, string> {
    const out: Record<string, string> = {};
    if (body && typeof body === "object") {
        for (const [k, v] of Object.entries(body as Record<string, unknown>)) {
            if (Array.isArray(v) && typeof v[0] === "string") out[k] = v[0];
        }
    }
    return out;
}

export function useApiTokens(userId?: number) {
    const endpoint = userId ? `/api/user/users/${userId}/tokens` : "/api/auth/tokens";
    const reauth = useReauth();

    // 讀不到時 `failed`，直到有答案放上畫面。/ A failed read sets `failed` until an answer is put on screen.
    const list = useOrderedList<ApiToken[] | null>({
        initial: null,
        auto: false,
        read: async () => {
            const res = await apiFetch(endpoint);
            if (!res.ok) return { ok: false };
            // 200 但內容壞了：讀不到，不是「沒有 token」。/ A 200 with a broken body is a failure, not "no tokens".
            const body = await readJson(res);
            return Array.isArray(body) ? { ok: true, list: sortTokens(body as ApiToken[]) } : { ok: false };
        },
    });
    const { load: reload, restart, write, failed } = list;
    // 換了一個人（管理員看別人的）：之前的答案作廢，畫面先清空（不顯示上一個人的），重讀。/ Another person (an admin's
    // view): earlier answers are void, the screen is cleared first (never the previous person's), read again.
    useEffect(() => {
        restart(null);
    }, [endpoint, restart]);

    const create = useCallback(
        (body: NewTokenBody): Promise<CreateResult> =>
            write<CreateResult>(async () => {
                const send = (proof?: unknown) => apiFetch("/api/auth/tokens", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(proof ? { ...body, reauth: proof } : body) });
                let res = await send();
                let data = await readJson(res);
                const methods = needsReauth(res.status, data);
                if (methods) {
                    const proof = await reauth.request(methods);
                    if (!proof) return { ok: false, value: { ok: false, cancelled: true } };
                    res = await send(proof);
                    data = await readJson(res);
                }
                if (res.status === 201) {
                    // 密鑰只回給建立視窗；清單照 id 加上那一把（自己的通知可能已經把它讀進來了）。/ The secret goes back to
                    // the dialog only; the list gets that token by id (its own notification may have read it in already).
                    const d = data as { token: ApiToken; secret: string };
                    return {
                        ok: true,
                        change: (prev) => (prev ? sortTokens(upsertById(prev, d.token)) : prev),
                        value: { ok: true, token: d.token, secret: d.secret },
                    };
                }
                const b = (data ?? {}) as { error?: string; detail?: string };
                return { ok: false, value: { ok: false, errors: fieldErrors(data), message: b.error ?? b.detail } };
            }),
        [reauth, write]
    );

    const revoke = useCallback(
        (t: ApiToken): Promise<boolean> =>
            write<boolean>(async () => {
                const res = await apiFetch(userId ? `/api/user/users/${userId}/tokens/${t.id}` : `/api/auth/tokens/${t.id}`, { method: "DELETE" });
                const ok = res.ok || res.status === 404;
                if (!ok) return { ok, value: false };
                // 馬上標成撤銷了（撤銷鈕跟著消失，重讀途中不會再撤一次；撤銷的 token 仍列著，詳細資訊也還開著）；撤銷會切掉它開著的
                // 連線與瀏覽器，數字先歸零（重讀再對一次）。
                // Marked revoked at once (its revoke button goes, so it cannot be revoked twice while the re-read runs;
                // revoked tokens stay listed, and its details stay open); revoking ends its open sessions and browsers, so
                // their counts go to zero (the re-read confirms).
                const revoked: Partial<ApiToken> = { revoked_at: new Date().toISOString(), active: false, sessions: 0, browsers: 0 };
                return { ok, change: (prev) => (prev ? sortTokens(patchById(prev, t.id, revoked)) : prev), value: true };
            }),
        [userId, write]
    );

    // 讀不到、還沒有清單：當成空的（不一直轉圈）。/ Failed with no list yet: an empty one (no endless spinner).
    return { tokens: list.data ?? (failed ? [] : null), failed, reload, create, revoke, reauthDialog: reauth.dialog };
}
