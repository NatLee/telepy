/**
 * 管理區「伺服器狀態」的資料：`GET /api/site/health`（每次都重跑 doctor 的檢查，所以只在進頁面和按重新整理時抓，
 * 不輪詢；進頁面時審計鏈沿用後端背景最近一次的驗證，重新整理才帶 `?fresh=1` 現在驗），以及「已確認」：`POST /api/site/health/ack`（要再驗證時呼叫 `requestReauth` 後重送一次）、
 * `DELETE /api/site/health/ack/{id}`。兩者都回整份結果，直接換上。重新封存審計鏈：`GET /api/site/health/audit`（試算）與
 * `POST /api/site/health/audit/reseal`（一樣要再驗證、回整份結果加上 `resealed`）。
 * Data for the admin "Server health" page: `GET /api/site/health` (every call reruns the doctor checks, so it loads
 * on open and on Refresh only — no polling; on open the audit chain reuses the backend's background verification,
 * Refresh asks for a fresh one with `?fresh=1`), plus acknowledgements: `POST
 * /api/site/health/ack` (retried once with a proof from `requestReauth` when asked) and `DELETE
 * /api/site/health/ack/{id}`. Both answer the whole result, which replaces the current one. Re-sealing the audit
 * chain: `GET /api/site/health/audit` (the dry run) and `POST /api/site/health/audit/reseal` (re-authentication
 * the same way; answers the whole result plus `resealed`).
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { useWaits } from "@/hooks/useWaits";
import { apiFetch, readJson } from "@/lib/api";
import { parseReseal, parseResealPlan, type AuditReseal, type AuditResealPlan } from "@/lib/auditReseal";
import { classifyAckError, type AckFailure } from "@/lib/healthAck";
import { longFetch, LongRequestLost } from "@/lib/longFetch";
import type { MfaMethod, MfaProof } from "@/lib/mfa";
import { parseServerHealth, type HealthCheck, type ServerHealth } from "@/lib/serverHealth";
import type { AuditWork } from "@/lib/waits";

/** 確認 / 取消的結果：成功、取消了再驗證、或失敗的原因。/ The outcome: done, re-authentication cancelled, or why it failed. */
export type AckOutcome = { kind: "ok" } | { kind: "cancelled" } | Exclude<AckFailure, { kind: "reauth" }>;

/**
 * 重新封存的結果：成功時附上每張表做了什麼，還有之後的檢查說它完好了沒有；`lost` = 連線斷了，不知道做成了沒有。
 * A re-seal's outcome; on success, what was done per table, and whether the check after it found the log intact; `lost`: the connection was cut, and whether it was
 * done isn't known.
 */
export type ResealOutcome = { kind: "ok"; resealed: AuditReseal[]; intact: boolean } | { kind: "cancelled" } | { kind: "lost" } | Exclude<AckFailure, { kind: "reauth" }>;

type RequestReauth = (methods: MfaMethod[]) => Promise<MfaProof | null>;

interface Answered {
    ok: boolean;
    status: number;
    body: unknown;
}

const answered = async (res: Response): Promise<Answered> => ({ ok: res.ok, status: res.status, body: await readJson<unknown>(res) });

/**
 * 用 `send` 送出，被要求再驗證時問一次再重送；回最後的內容或失敗原因。/ Sent with `send`, once more with a proof when asked; the final
 * body or why it failed.
 */
async function postWithReauth(
    send: (init: RequestInit) => Promise<Answered>,
    body: Record<string, unknown>,
    requestReauth: RequestReauth,
): Promise<{ kind: "done"; body: unknown } | { kind: "cancelled" } | Exclude<AckFailure, { kind: "reauth" }>> {
    const post = (reauth?: MfaProof) => send({ method: "POST", body: JSON.stringify({ ...body, ...(reauth ? { reauth } : {}) }) });
    let res = await post();
    if (res.ok) return { kind: "done", body: res.body };
    const failure = classifyAckError(res.status, res.body);
    if (failure.kind !== "reauth") return failure;
    const proof = await requestReauth(failure.methods as MfaMethod[]);
    if (!proof) return { kind: "cancelled" };
    res = await post(proof);
    if (res.ok) return { kind: "done", body: res.body };
    const again = classifyAckError(res.status, res.body);
    return again.kind === "reauth" ? { kind: "other", message: null } : again;
}

export function useServerHealth() {
    const [health, setHealth] = useState<ServerHealth | null>(null);
    const [failed, setFailed] = useState(false);
    const [busy, setBusy] = useState(false);
    /** 試算、重新封存還在做：做到哪。/ The dry run or the re-seal still running: how far it is. */
    const { waits: auditWaits, start } = useWaits<AuditWork>();

    /** 最新的結果是第幾份；重抓在送出時就拿號。晚回來的重抓比畫面上的舊，不能蓋掉它。/ The number of the newest result; a reload takes its own when it is sent. One that comes back late is older than what is on the page, and must not take its place. */
    const turn = useRef(0);

    // 回傳有沒有拿到（重新整理鈕的勾勾）。`fresh` = 審計鏈現在驗。/ Answers whether it arrived (the Refresh button's check); `fresh` = verify the audit chain now.
    const reload = useCallback(async (fresh = false): Promise<boolean> => {
        const mine = ++turn.current;
        setBusy(true);
        try {
            const res = await apiFetch(fresh ? "/api/site/health?fresh=1" : "/api/site/health");
            const parsed = res.ok ? parseServerHealth(await readJson<unknown>(res)) : null;
            if (mine === turn.current) {
                setHealth(parsed);
                setFailed(!parsed);
            }
            return !!parsed;
        } catch {
            if (mine === turn.current) setFailed(true);
            return false;
        } finally {
            if (mine === turn.current) setBusy(false);
        }
    }, []);

    useEffect(() => {
        void reload();
    }, [reload]);

    /** 換上回應裡的整份結果，也回傳它；形狀不對就重抓。/ Take the whole result from an answer, and answer it; reload when it looks wrong. */
    const apply = useCallback(
        (body: unknown): ServerHealth | null => {
            const parsed = parseServerHealth(body);
            if (parsed) {
                turn.current++;
                setHealth(parsed);
                setFailed(false);
                setBusy(false);
            } else void reload();
            return parsed;
        },
        [reload],
    );

    // 結果變了 / 已經不是問題：重抓，讓頁面顯示現在的樣子。/ Changed or no longer a problem: reload to show what is there now.
    const settle = useCallback(
        (f: Exclude<AckFailure, { kind: "reauth" }>) => {
            if (f.kind === "changed" || f.kind === "notAProblem") void reload();
            return f;
        },
        [reload],
    );

    const acknowledge = useCallback(
        async (check: HealthCheck, note: string, requestReauth: RequestReauth): Promise<AckOutcome> => {
            try {
                const send = async (init: RequestInit) => answered(await apiFetch("/api/site/health/ack", init));
                const res = await postWithReauth(send, { check_id: check.id, fingerprint: check.fingerprint, note: note.trim() }, requestReauth);
                if (res.kind !== "done") return res.kind === "cancelled" ? res : settle(res);
                apply(res.body);
                return { kind: "ok" };
            } catch {
                return { kind: "other", message: null };
            }
        },
        [apply, settle],
    );

    /** 送一個走遍稽核紀錄的請求，做的時候 `auditWaits` 說做到哪。/ A request that goes through the whole audit log; `auditWaits` says how far it is meanwhile. */
    const walk = useCallback(
        async (what: AuditWork, path: string, init?: RequestInit): Promise<Answered> => {
            const { told, end } = start(what);
            try {
                return await longFetch<unknown>(path, init, told);
            } finally {
                end();
            }
        },
        [start],
    );

    /** 試算重新封存（每次打開視窗都重抓）。/ The re-seal dry run (fetched whenever the dialog opens). */
    const loadAuditPlan = useCallback(async (): Promise<AuditResealPlan | null> => {
        try {
            const res = await walk("auditPlan", "/api/site/health/audit");
            return res.ok ? parseResealPlan(res.body) : null;
        } catch {
            return null;
        }
    }, [walk]);

    const reseal = useCallback(
        async (fingerprint: string, note: string, requestReauth: RequestReauth): Promise<ResealOutcome> => {
            try {
                const res = await postWithReauth((init) => walk("auditReseal", "/api/site/health/audit/reseal", init), { fingerprint, note: note.trim() }, requestReauth);
                if (res.kind !== "done") return res.kind === "cancelled" ? res : settle(res);
                const list = res.body && typeof res.body === "object" ? (res.body as Record<string, unknown>).resealed : null;
                const audit = apply(res.body)?.checks.find((c) => c.id === "audit_log");
                return { kind: "ok", resealed: Array.isArray(list) ? list.flatMap((r) => parseReseal(r) ?? []) : [], intact: audit?.status === "ok" };
            } catch (e) {
                if (!(e instanceof LongRequestLost)) return { kind: "other", message: null };
                void reload();
                return { kind: "lost" };
            }
        },
        [apply, settle, walk, reload],
    );

    const unacknowledge = useCallback(
        async (check: HealthCheck): Promise<boolean> => {
            if (!check.id) return false;
            try {
                const res = await apiFetch(`/api/site/health/ack/${encodeURIComponent(check.id)}`, { method: "DELETE" });
                if (!res.ok) return false;
                apply(await readJson<unknown>(res));
                return true;
            } catch {
                return false;
            }
        },
        [apply],
    );

    return { health, failed, busy, reload, acknowledge, unacknowledge, loadAuditPlan, reseal, auditWaits };
}
