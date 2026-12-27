/**
 * 網站設定 → 登入 → 單一登入：身分提供者清單、新增 / 修改 / 刪除、discovery 檢查與試登入（`/api/site/oidc*`）。
 * Site settings → Sign-in → single sign-on: the providers, create / change / delete, the discovery check and the
 * test sign-in (`/api/site/oidc*`).
 * 每個寫入都回整份清單，照答案的順序套用（`useOrderedList`，#734）。/ Every write answers the whole list, applied in the
 * order of the answers (`useOrderedList`, #734).
 */
import { useCallback } from "react";
import { useOrderedList } from "@/hooks/useOrderedList";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { refreshSignInLook } from "@/hooks/useSignInLook";
import { useI18n } from "@/lib/i18n";
import { lockOutOf, type GroupRule, type LockOut, type ScimGroupsAs } from "@/lib/sso";
import { useToast } from "@/components/ui/Toast";

export interface OidcProvider {
    id: number;
    slug: string;
    name: string;
    issuer: string;
    client_id: string;
    has_secret: boolean;
    scopes: string;
    username_from: "email" | "preferred_username";
    allowed_domains: string[];
    create_users: boolean;
    link_by_email: boolean;
    enabled: boolean;
    created_at: string;
    updated_at: string;
    callback_url: string;
    links: number;
    groups_claim: string;
    required_groups: string[];
    group_rules: GroupRule[];
    end_session?: boolean;
    post_logout_url?: string;
    /** SCIM 推送的群組變成角色或群組（舊後端沒有 = 角色）。/ What SCIM-pushed groups become (absent = role). */
    scim_groups_as?: ScimGroupsAs;
    /** SCIM 帳號同步。/ SCIM provisioning. */
    scim?: { active: boolean; prefix: string; created_at: string | null; last_used_at: string | null; users: number; groups: number };
}

export interface OidcList {
    providers: OidcProvider[];
    callback_base: string;
    public_url_set: boolean;
    /** 規則可以指向的角色（欄位名稱沒改）。/ The roles rules may point at (the field kept its name). */
    user_groups?: { id: number; name: string }[];
    /** 規則可以指向的管理員維護的群組。/ The admin-kept groups rules may point at. */
    share_groups?: { id: number; name: string }[];
    /** SCIM 的基底網址。/ The SCIM base URL. */
    scim_base?: string;
}

export interface Discovery {
    ok: boolean;
    issuer: string | string[];
    authorization_endpoint?: string;
    token_endpoint?: string;
    jwks_uri?: string;
    end_session_endpoint?: string | null;
    keys?: number;
    pkce?: "S256" | "unlisted";
    error?: string | null;
}

/** 表單送出的欄位；`client_secret` 沒給 = 不動，空字串 = 拿掉。/ The form's fields; omitted secret = keep, "" = remove. */
export interface ProviderDraft {
    name: string;
    slug: string;
    issuer: string;
    client_id: string;
    client_secret?: string;
    scopes: string;
    username_from: "email" | "preferred_username";
    allowed_domains: string[];
    create_users: boolean;
    link_by_email: boolean;
    enabled: boolean;
    groups_claim: string;
    required_groups: string[];
    group_rules: GroupRule[];
    end_session: boolean;
    scim_groups_as: ScimGroupsAs;
}

/** 欄位錯誤（`{field: [msg]}`）。/ Field errors. */
export type FieldErrors = Partial<Record<keyof ProviderDraft, string>>;

function fieldErrors(data: unknown): FieldErrors | null {
    if (!data || typeof data !== "object") return null;
    const out: FieldErrors = {};
    for (const [k, v] of Object.entries(data as Record<string, unknown>)) {
        if (Array.isArray(v) && typeof v[0] === "string") out[k as keyof ProviderDraft] = v[0];
    }
    return Object.keys(out).length ? out : null;
}

/** 一次被拒絕的寫入：會把誰擋在外面、哪些欄位有錯，或只有一句話可以說。/ A refused write: whom it would lock out, which fields are wrong, or only a message to show. */
interface Refused {
    lockOut: LockOut | null;
    errors: FieldErrors | null;
    message: string;
}

/** 「他們會進不來，還是要關掉嗎？」/ "They couldn't sign in: turn it off anyway?" */
export type AskLockOut = (who: LockOut) => Promise<boolean>;

/** 看得懂的清單，否則 null（200 但內容壞了不能變成空清單）。/ A list that makes sense, else null (a 200 with a broken
 *  body must never become an empty list). */
function asList(data: OidcList | null): OidcList | null {
    return data && Array.isArray(data.providers) ? data : null;
}

/**
 * 提供者變了：登入頁的按鈕跟著重問（不管這個設定頁還在不在；這個瀏覽器登出後馬上看得到）。
 * The providers changed: the sign-in page's buttons are asked again (whether or not this settings page is still
 * there; seen right after signing out in this browser).
 */
function providersChanged() {
    refreshSignInLook();
}

export function useOidcProviders() {
    const { t } = useI18n();
    const { showSuccess, showError } = useToast();
    // 讀不到時 `failed`，直到有答案放上畫面（讀到的，或寫入的）。/ A failed read sets `failed` until an answer is put
    // on screen (a read's or a write's).
    const providers = useOrderedList<OidcList | null>({
        initial: null,
        read: async () => {
            const res = await apiFetch("/api/site/oidc");
            const data = res.ok ? asList(await readJson<OidcList>(res)) : null;
            return data ? { ok: true, list: data } : { ok: false };
        },
    });
    const { load, write, failed } = providers;
    const list = providers.data;

    /** 送一次寫入：成功（回整份清單）= null，不然就是為什麼不行。/ One write: null when it went through (the whole list comes back), else why not. */
    const send = useCallback(
        (method: "POST" | "PATCH" | "DELETE", path: string, body?: object): Promise<Refused | null> =>
            write<Refused | null>(async () => {
                const res = await apiFetch(`/api/site/oidc${path}`, { method, ...(body && { body: JSON.stringify(body) }) });
                const data = await readJson<OidcList>(res);
                if (res.ok) {
                    providersChanged();
                    return { ok: true, list: asList(data), value: null };
                }
                const lockOut = lockOutOf(data);
                return { ok: false, value: { lockOut, errors: lockOut ? null : fieldErrors(data), message: responseError(res, data, t("sso.admin.saveFailed")) } };
            }),
        [write, t]
    );

    /**
     * 改一個提供者。關掉它會讓只靠它登入的人進不來時，後端先回 409：問過（`ask`）、確定了，才帶 `confirm_lock_out` 再送
     * 一次；不要就什麼都沒改，回答裡留著 `lockOut`。清單上的開關和修改的視窗都走這裡。
     * Change a provider. When switching it off would lock out people who sign in only through it, the backend answers 409
     * first: ask (`ask`), and only a yes sends it again with `confirm_lock_out`; on a no nothing has changed and the
     * answer keeps its `lockOut`. The switch in the list and the editor both come through here.
     */
    const change = useCallback(
        async (id: number, body: Partial<ProviderDraft>, ask: AskLockOut): Promise<Refused | null> => {
            const first = await send("PATCH", `/${id}`, body);
            if (!first?.lockOut || !(await ask(first.lockOut))) return first;
            return send("PATCH", `/${id}`, { ...body, confirm_lock_out: true });
        },
        [send]
    );

    /** 清單上的開關。/ The switch in the list. */
    const toggle = useCallback(
        async (p: OidcProvider, enabled: boolean, ask: AskLockOut): Promise<void> => {
            const no = await change(p.id, { enabled }, ask);
            if (no && !no.lockOut) showError(no.message);
        },
        [change, showError]
    );

    /** 存檔：成功回 null；沒存就回欄位錯誤（`{}` = 沒有欄位可標：原因已經說了，或問過之後決定不關）。/ Save: null on
     *  success; not saved = the field errors (`{}` = no field to mark: the reason was shown, or the answer was not to turn it off). */
    const save = useCallback(
        async (id: number | null, draft: ProviderDraft, ask: AskLockOut): Promise<FieldErrors | null> => {
            const no = id ? await change(id, draft, ask) : await send("POST", "", draft);
            if (!no) {
                showSuccess(t(id ? "sso.admin.saved" : "sso.admin.added", { name: draft.name }));
                return null;
            }
            if (!no.lockOut && !no.errors) showError(no.message);
            return no.errors ?? {};
        },
        [change, send, showError, showSuccess, t]
    );

    /** 刪除提供者；只靠它登入的人還在 → 回傳那些帳號（不能硬刪）。/ Delete; answers who would be locked out, if anybody (there is no "anyway"). */
    const remove = useCallback(
        async (p: OidcProvider): Promise<LockOut | null> => {
            const no = await send("DELETE", `/${p.id}`);
            if (!no) showSuccess(t("sso.admin.removed", { name: p.name }));
            else if (!no.lockOut) showError(no.message);
            return no?.lockOut ?? null;
        },
        [send, showError, showSuccess, t]
    );

    const discover = useCallback(async (issuer: string): Promise<Discovery | { fieldError: string }> => {
        const res = await apiFetch("/api/site/oidc/discover", { method: "POST", body: JSON.stringify({ issuer }) });
        const data = await readJson<Discovery & { issuer?: string | string[] }>(res);
        if (res.ok && data) return data;
        const err = Array.isArray(data?.issuer) ? data.issuer[0] : responseError(res, data, t("sso.admin.checkFailed"));
        return { fieldError: err };
    }, [t]);

    /** 試登入：整頁到身分提供者，回來是 `/tunnels/sso?test=…`。/ A test sign-in: leave for the provider. */
    const test = useCallback(
        async (p: OidcProvider) => {
            const res = await apiFetch(`/api/site/oidc/${p.id}/test`, { method: "POST", body: "{}" });
            const data = await readJson<{ url?: string }>(res);
            if (res.ok && data?.url) window.location.assign(data.url);
            else showError(responseError(res, data, t("sso.admin.testFailed")));
        },
        [showError, t]
    );

    /** 重抓清單（SCIM 權杖換了之後）。/ Reload the list (after a SCIM token change). */
    const refresh = useCallback(async () => {
        await load();
    }, [load]);

    /** 建立 / 換掉 SCIM 權杖（回原始回應，讓呼叫的人處理「確認是你」）。/ Make a SCIM token (raw response: the caller handles reauth). */
    const createScimToken = useCallback(
        // 一次寫入（清單上的 SCIM 狀態會變）；回答只有新權杖，所以清單照規則重讀。回應的內容留給呼叫的人讀。
        // A write (the list's SCIM state changes); its answer is only the new token, so the rule reads the list again.
        // The response body is left for the caller to read.
        (p: OidcProvider, reauth: unknown): Promise<Response> =>
            write<Response>(async () => {
                const res = await apiFetch(`/api/site/oidc/${p.id}/scim-token`, { method: "POST", body: JSON.stringify({ reauth: reauth ?? null }) });
                return { ok: res.ok, value: res };
            }),
        [write]
    );

    const removeScimToken = useCallback(
        (p: OidcProvider): Promise<void> =>
            write<void>(async () => {
                const res = await apiFetch(`/api/site/oidc/${p.id}/scim-token`, { method: "DELETE" });
                const data = await readJson<OidcList>(res);
                if (res.ok) {
                    showSuccess(t("scim.removed"));
                    return { ok: true, list: asList(data), value: undefined };
                }
                showError(responseError(res, data, t("sso.admin.saveFailed")));
                return { ok: false, value: undefined };
            }),
        [write, showError, showSuccess, t]
    );

    return { list, failed, save, toggle, remove, discover, test, refresh, createScimToken, removeScimToken };
}
