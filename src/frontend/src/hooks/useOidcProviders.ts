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
import type { GroupRule, ScimGroupsAs } from "@/lib/sso";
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

/** 會被鎖在外面的帳號（最多 20 個名字 + 總數）。/ Accounts that would be locked out (up to 20 names + the count). */
export interface LockOut {
    users: string[];
    count: number;
}

interface LockOutBody {
    code?: string;
    users?: string[];
    count?: number;
}

function lockOutOf(b: LockOutBody): LockOut {
    const users = Array.isArray(b.users) ? b.users.filter((u): u is string => typeof u === "string") : [];
    return { users, count: typeof b.count === "number" ? b.count : users.length };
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

    /** 存檔：成功回 null，欄位錯誤回那些錯誤。/ Save: null on success, else the field errors. */
    const save = useCallback(
        (id: number | null, draft: ProviderDraft): Promise<FieldErrors | null> =>
            write<FieldErrors | null>(async () => {
                const res = await apiFetch(id ? `/api/site/oidc/${id}` : "/api/site/oidc", { method: id ? "PATCH" : "POST", body: JSON.stringify(draft) });
                const data = await readJson<OidcList>(res);
                if (res.ok) {
                    providersChanged();
                    showSuccess(t(id ? "sso.admin.saved" : "sso.admin.added", { name: draft.name }));
                    return { ok: true, list: asList(data), value: null };
                }
                const errors = fieldErrors(data);
                if (errors) return { ok: false, value: errors };
                showError(responseError(res, data, t("sso.admin.saveFailed")));
                return { ok: false, value: {} };
            }),
        [write, showError, showSuccess, t]
    );

    /**
     * 開關提供者。關掉會讓只靠它登入的人進不來時，後端回 409 `would_lock_out`：回傳那些帳號讓頁面問一次，
     * 確定之後帶 `confirm_lock_out` 再送。
     * Switch a provider on or off. When switching it off would lock out people who sign in only through it, the
     * backend answers 409 `would_lock_out`: the accounts come back so the page can ask, then it sends `confirm_lock_out`.
     */
    const toggle = useCallback(
        (p: OidcProvider, enabled: boolean, confirmLockOut = false): Promise<LockOut | null> =>
            write<LockOut | null>(async () => {
                const res = await apiFetch(`/api/site/oidc/${p.id}`, { method: "PATCH", body: JSON.stringify(confirmLockOut ? { enabled, confirm_lock_out: true } : { enabled }) });
                const data = await readJson<OidcList & LockOutBody>(res);
                if (res.ok) {
                    providersChanged();
                    return { ok: true, list: asList(data), value: null };
                }
                if (res.status === 409 && data?.code === "would_lock_out") return { ok: false, value: lockOutOf(data) };
                showError(responseError(res, data, t("sso.admin.saveFailed")));
                return { ok: false, value: null };
            }),
        [write, showError, t]
    );

    /** 刪除提供者；只靠它登入的人還在 → 409，回傳那些帳號（不能硬刪）。/ Delete; 409 names who would be locked out. */
    const remove = useCallback(
        (p: OidcProvider): Promise<LockOut | null> =>
            write<LockOut | null>(async () => {
                const res = await apiFetch(`/api/site/oidc/${p.id}`, { method: "DELETE" });
                const data = await readJson<OidcList & LockOutBody>(res);
                if (res.ok) {
                    providersChanged();
                    showSuccess(t("sso.admin.removed", { name: p.name }));
                    return { ok: true, list: asList(data), value: null };
                }
                if (res.status === 409 && data?.code === "would_lock_out") return { ok: false, value: lockOutOf(data) };
                showError(responseError(res, data, t("sso.admin.saveFailed")));
                return { ok: false, value: null };
            }),
        [write, showError, showSuccess, t]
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
