/**
 * 同意畫面上「給哪些權限、哪些通道」的選擇：MCP / CLI 的同意頁（`useOAuthConsent`）與用代碼登入 CLI 的核可頁
 * （`useDeviceConsent`）共用，規則在 `lib/oauthFlow.ts`（`startingChoices` / `decisionChoices` / `choicesReady`，有測試）。
 * 另外 `sendDecision` = 送出決定，帳號有兩步驟驗證時先再驗證、伺服器中途要求再驗證就問一次。
 * The "which permissions, which tunnels" choices of a consent screen, shared by the MCP / CLI consent page
 * (`useOAuthConsent`) and the page that approves a CLI sign-in with a code (`useDeviceConsent`); the rules are in
 * `lib/oauthFlow.ts` (`startingChoices` / `decisionChoices` / `choicesReady`, tested). `sendDecision` posts a decision,
 * stepping up first for two-step accounts and once more when the server asks for it.
 */
import { useCallback, useMemo, useState } from "react";
import { apiFetch, readJson } from "@/lib/api";
import { needsReauth, type MfaMethod, type MfaProof } from "@/lib/mfa";
import { choicesReady, decisionChoices, keptChoices, matchesTunnel, startingChoices, type HeldAccess, type StartingChoices } from "@/lib/oauthFlow";

export interface ConsentScope {
    name: string;
    description: string;
    /** 要明說才給、不預先勾（`tunnels:join`；舊伺服器沒有這個欄位）。/ Given only when named, not pre-ticked (older servers omit it). */
    opt_in?: boolean;
}

export interface ConsentTunnel {
    id: number;
    name: string;
    permission: string | null;
}

/**
 * `scopes` / `tunnels` = 伺服器這次提出的（還沒載入 = 空陣列）。載入後呼叫 `start(…)`，從預設的勾選、現在的通道範圍開始。
 * `scopes` / `tunnels` = what the server offers this time (empty until loaded). Call `start(…)` once loaded: the default
 * ticks and the tunnels held now.
 */
export function useConsentChoices(scopes: readonly ConsentScope[], tunnels: readonly ConsentTunnel[]) {
    const [selectedScopes, setSelectedScopes] = useState<string[]>([]);
    /** all = 全部通道（含之後才有的）；some = 只限勾選的。/ all = every tunnel, later ones too; some = only the ticked ones. */
    const [tunnelMode, setTunnelMode] = useState<"all" | "some">("all");
    const [tunnelIds, setTunnelIds] = useState<number[]>([]);
    const [tunnelQuery, setTunnelQuery] = useState("");
    /** 現在有的（重新登入時）：哪些要自己再勾、限了幾條通道。/ What is held now (signing in again). */
    const [held, setHeld] = useState<Pick<StartingChoices, "had" | "limited"> | null>(null);

    /** 新的請求：從預設開始（要明說的不勾），通道照現在的登入 `earlier`，沒有就是全部。
     *  A new request: start from the defaults, with the tunnels of the sign-in held now (`earlier`), else every tunnel. */
    const start = useCallback((offered: readonly ConsentScope[], earlier: readonly HeldAccess[] = [], available: readonly ConsentTunnel[] = []) => {
        const first = startingChoices(offered, earlier, available.map((x) => x.id));
        setSelectedScopes(first.selectedScopes);
        setTunnelMode(first.tunnelMode);
        setTunnelIds(first.tunnelIds);
        setTunnelQuery("");
        setHeld({ had: first.had, limited: first.limited });
    }, []);

    /** 同一個請求重新載入：留下還有效的選擇，不擴大（`keptChoices`）。/ The same request reloaded: keep what is still valid. */
    const keep = useCallback(
        (offered: readonly ConsentScope[], available: readonly ConsentTunnel[]) => {
            const kept = keptChoices({ selectedScopes, tunnelMode, tunnelIds }, offered, available.map((x) => x.id));
            setSelectedScopes(kept.selectedScopes);
            setTunnelMode(kept.tunnelMode);
            setTunnelIds(kept.tunnelIds);
        },
        [selectedScopes, tunnelMode, tunnelIds]
    );

    const toggleScope = useCallback((name: string) => {
        setSelectedScopes((prev) => (prev.includes(name) ? prev.filter((s) => s !== name) : [...prev, name]));
    }, []);

    const toggleTunnel = useCallback((id: number) => {
        setTunnelIds((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
    }, []);

    const allTunnels = useMemo(() => [...tunnels], [tunnels]);
    const shownTunnels = useMemo(() => allTunnels.filter((x) => matchesTunnel(x.name, tunnelQuery)), [allTunnels, tunnelQuery]);

    /** 勾 / 取消目前搜尋結果裡的全部。/ Tick or untick every tunnel the search shows. */
    const setShownTunnels = useCallback(
        (on: boolean) => {
            const ids = shownTunnels.map((x) => x.id);
            setTunnelIds((prev) => (on ? [...new Set([...prev, ...ids])] : prev.filter((id) => !ids.includes(id))));
        },
        [shownTunnels]
    );

    const picked = { selectedScopes, tunnelMode, tunnelIds };
    return {
        state: { selectedScopes, tunnelMode, tunnelIds, tunnelQuery, allTunnels, shownTunnels, held },
        actions: { toggleScope, toggleTunnel, setTunnelMode, setTunnelQuery, setShownTunnels },
        start,
        keep,
        /** 至少一個權限、需要時至少一條通道。/ At least one scope, and a tunnel when needed. */
        ready: choicesReady(picked),
        /** 核可時送出的選擇。/ What an approval sends. */
        body: () => decisionChoices(scopes, picked),
    };
}

/**
 * 送出決定：核可且帳號要求再驗證 → 先問；伺服器回 403 reauth_required（頁面開著時才啟用兩步驟）→ 問一次再送。
 * 取消再驗證 = null（什麼都沒送出）。
 * Send a decision: an approval on an account that needs it steps up first; a 403 reauth_required (two-step turned on
 * while the page was open) asks once and sends again. A cancelled step-up = null (nothing was sent).
 */
export async function sendDecision<T>(
    path: string,
    body: Record<string, unknown>,
    approve: boolean,
    reauth: { required: boolean; methods: MfaMethod[] } | undefined,
    askProof: (methods: MfaMethod[]) => Promise<MfaProof | null>
): Promise<{ res: Response; data: T | null } | null> {
    const send = async (b: Record<string, unknown>) => {
        const res = await apiFetch(path, { method: "POST", body: JSON.stringify(b) });
        return { res, data: await readJson<T>(res) };
    };
    let sent = body;
    // 核可 = 讓對方拿到 SSH 權限：有兩步驟驗證的帳號先再驗證。/ Step up before granting SSH access.
    if (approve && reauth?.required) {
        const proof = await askProof(reauth.methods);
        if (!proof) return null;
        sent = { ...body, reauth: proof };
    }
    const first = await send(sent);
    const methods = approve && !sent.reauth ? needsReauth(first.res.status, first.data) : null;
    if (!methods) return first;
    const proof = await askProof(methods);
    if (!proof) return null;
    return send({ ...sent, reauth: proof });
}
