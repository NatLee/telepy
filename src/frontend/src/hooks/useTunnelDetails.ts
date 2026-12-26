/**
 * 通道詳細資訊視窗的邏輯:載入通道、可編輯的主機別名 / 公鑰 / 描述(只送有改的欄位),
 * 後端的欄位錯誤(別名或公鑰與別條通道重複)顯示在對應欄位旁。
 * Tunnel details dialog logic: load the tunnel, edit alias / public key / description (only changed
 * fields are sent), and surface the backend's field errors (duplicate alias or key) next to the field.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { apiFetch, readJson, responseError } from "@/lib/api";
import { useToast } from "@/components/ui/Toast";
import { useDraft, useDraftFields } from "@/hooks/useDraft";
import { useReauth } from "@/hooks/useReauth";
import { useI18n } from "@/lib/i18n";
import { needsReauth } from "@/lib/mfa";
import { useTunnelNameError } from "@/components/tunnels/TunnelNameHelp";
import { serverNameErrorKey } from "@/lib/tunnelName";
import { keyProblem } from "@/lib/sshKeys";
import { parseLabels, sameLabels } from "@/lib/tunnelLabels";
import type { TranslationKey } from "@/locales/en";
import type { Tunnel, TunnelEndpoint, TunnelWayIn } from "@/types/tunnel";

export interface TunnelDetails {
    id: number;
    host_friendly_name: string;
    /** 裝置公鑰：只給 owner / ADMIN，其他人 null。/ Device key: owner / ADMIN only, null for everyone else. */
    key: string | null;
    reverse_port: number;
    description: string | null;
    user_permission: "owner" | "admin" | "edit" | "view" | null;
    is_owner: boolean;
    can_edit: boolean;
    created_at?: string;
    updated_at?: string;
    shared_with_count?: number;
    labels?: string[];
    /** 開 session 前要確認是你。/ Sessions ask for a step-up first. */
    require_step_up?: boolean;
    /** 網頁終端機會錄影。/ Web terminal sessions are recorded. */
    record_sessions?: boolean;
    terminal_detach_policy?: "user" | "never";
    /** 裝置的位址與基本狀況（能登入裝置的人才有，否則 null）。/ Addresses and facts (null when hidden). */
    endpoint?: TunnelEndpoint | null;
    /** 裝置怎麼連 Telepy（看得到通道的人都有）。/ How the device reaches Telepy (every viewer). */
    way_in?: TunnelWayIn | null;
}

export type TunnelForm = { host_friendly_name: string; key: string; description: string };
export type TunnelFormErrors = Partial<Record<keyof TunnelForm | "labels", string>>;

const PROBLEM: Record<NonNullable<ReturnType<typeof keyProblem>>, TranslationKey> = {
    invalid: "keys.problem.invalid",
    multiline: "keys.problem.multiline",
    dsa: "keys.problem.dsa",
    rsaShort: "keys.problem.rsaShort",
};

/**
 * 通道頁面的基本資料 / 裝置金鑰表單：讀 `GET …/keys/{id}`，只送改過的欄位，存好之後重讀（頁面不會關掉）。
 * `live` = 頁面上即時的那一筆（`useTunnelPage`）：它的權限 / 名稱 / 描述 / 標籤 / 金鑰一變就安靜重讀，表單只留改過的
 * 欄位，其他的跟著新的值；能不能編輯也先看它的權限。
 * The tunnel page's basics / device-key form: reads `GET …/keys/{id}`, sends only changed fields, and reloads after a
 * save (the page stays open). `live` is the page's live item (`useTunnelPage`): when its permission, name,
 * description, labels or key change the details are re-read quietly, the form keeps only the changed fields and the
 * rest follow the new values; the edit gating looks at its permission first.
 */
export function useTunnelDetails(tunnelId: number | null, onUpdate: () => void, live?: Pick<Tunnel, "user_permission" | "host_friendly_name" | "description" | "labels" | "key"> | null) {
    const { t } = useI18n();
    const nameError = useTunnelNameError();
    const [details, setDetails] = useState<TunnelDetails | null>(null);
    const [loading, setLoading] = useState(false);
    // 表單 = 讀到的值加上改過的欄位。/ The form is what was read with the changed fields on top.
    const savedForm = useMemo<TunnelForm>(() => ({ host_friendly_name: details?.host_friendly_name ?? "", key: details?.key ?? "", description: details?.description ?? "" }), [details]);
    const { value: form, set: setFormField, reset: resetForm } = useDraftFields(savedForm);
    const [errors, setErrors] = useState<TunnelFormErrors>({});
    // 標籤另外存（另一支 API：PUT …/labels）。/ Labels are kept apart (their own endpoint).
    const { value: labelsText, set: setLabelsTextState, reset: resetLabels } = useDraft((details?.labels ?? []).join(", "));
    const [isSaving, setIsSaving] = useState(false);
    const { showSuccess, showError } = useToast();
    const { request: requestReauth, dialog: reauthDialog } = useReauth();
    // 存好之後 +1：重讀一次，表單跟著新的值。/ Bumped after a save: reload so the form follows the new values.
    const [version, setVersion] = useState(0);
    const saved = () => setVersion((v) => v + 1);

    // 即時那一筆裡跟這張表單有關的值：一變就重讀。/ The live item's values this form cares about: a change re-reads.
    const liveStamp = live ? JSON.stringify([live.user_permission ?? null, live.host_friendly_name, live.description ?? null, live.labels ?? [], live.key ?? null]) : null;
    // 這條通道、這次存檔之後已經讀過了：再讀就是安靜的（留著改過的欄位與錯誤、失敗不吵）。
    // Already read for this tunnel since the last save: a further read is quiet (changed fields and errors stay, a failure says nothing).
    const readFor = useRef<string | null>(null);

    useEffect(() => {
        if (!tunnelId) return;
        let cancelled = false;
        const stamp = `${tunnelId}:${version}`;
        const first = readFor.current !== stamp;
        (async () => {
            if (first) {
                setLoading(true);
                setErrors({});
            }
            try {
                const res = await apiFetch(`/api/reverse/server/keys/${tunnelId}`);
                const data = await readJson<TunnelDetails>(res);
                if (cancelled) return;
                if (res.ok && data) {
                    setDetails(data);
                    if (first) {
                        // 換了通道或剛存好：整張表單從讀到的值重來。/ Another tunnel or just saved: the whole form starts from what was read.
                        readFor.current = stamp;
                        resetForm();
                        resetLabels();
                    }
                } else if (first) {
                    showError(responseError(res, data, t("tunnelDetails.fetchFailed")));
                }
            } catch (e) {
                if (!cancelled && first) showError(e instanceof Error ? e.message : t("tunnelDetails.fetchFailed"));
            } finally {
                if (!cancelled) setLoading(false);
            }
        })();
        return () => {
            cancelled = true;
        };
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [tunnelId, version, liveStamp]);

    // 權限先看即時的那一筆（被改了馬上跟著變），沒有才看讀到的。/ The live item's permission first (it follows a change at once), else what was read.
    const permission = live?.user_permission ?? details?.user_permission;
    const canEdit = !!details && permission !== "view";
    // 裝置金鑰只給 owner / ADMIN 看、也只有他們能換。/ Only owner / ADMIN see and change the device key.
    const canChangeKey = !!details && details.key !== null && (permission === "owner" || permission === "admin");
    const setField = (name: keyof TunnelForm, value: string) => {
        setFormField(name, value);
        // 刪掉而不是設成 undefined:合併 {...live, ...server} 時 undefined 會蓋掉即時檢查的錯誤。
        // Delete rather than set undefined, which would shadow the live error when merging.
        setErrors((e) => {
            if (!(name in e)) return e;
            const next = { ...e };
            delete next[name];
            return next;
        });
    };

    const setLabelsText = (value: string) => {
        setLabelsTextState(value);
        setErrors((e) => {
            if (!("labels" in e)) return e;
            const next = { ...e };
            delete next.labels;
            return next;
        });
    };
    const labelCheck = useMemo(() => parseLabels(labelsText), [labelsText]);
    const labelsChanged = !!details && !sameLabels(labelCheck.labels, details.labels ?? []);

    /** 只送有改的欄位。/ Only the changed fields. */
    const patch = useMemo(() => {
        if (!details) return {};
        const p: Partial<TunnelForm> = {};
        if (form.host_friendly_name.trim() !== details.host_friendly_name) p.host_friendly_name = form.host_friendly_name.trim();
        if (canChangeKey && form.key.trim() !== (details.key ?? "").trim()) p.key = form.key.trim();
        if (form.description !== (details.description ?? "")) p.description = form.description;
        return p;
    }, [details, form, canChangeKey]);
    const dirty = Object.keys(patch).length > 0 || labelsChanged;
    const keyChanged = patch.key !== undefined;
    // 名稱 / 描述 / 標籤有改（「基本資料」分頁上的點）。/ Name, description or labels changed (the Basics tab's dot).
    const basicsDirty = labelsChanged || Object.keys(patch).some((k) => k !== "key");

    // 即時檢查(後端會再檢查一次):別名必填、公鑰格式 / 強度。/ Live checks; the backend re-validates.
    const liveErrors: TunnelFormErrors = {};
    if (details && !form.host_friendly_name.trim()) liveErrors.host_friendly_name = t("tunnelDetails.nameRequired");
    // 改了名才照規則檢查（規則之前的舊名稱沒改就照樣能存）。/ Only a changed name is checked against the rule.
    else if (patch.host_friendly_name !== undefined) {
        const nameMsg = nameError(patch.host_friendly_name);
        if (nameMsg) liveErrors.host_friendly_name = nameMsg;
    }
    if (keyChanged) {
        const problem = form.key.trim() ? keyProblem(form.key) : "invalid";
        if (problem) liveErrors.key = t(PROBLEM[problem]);
    }
    if (labelCheck.invalid.length) liveErrors.labels = t("tunnelDetails.labelInvalid", { label: labelCheck.invalid[0] });
    else if (labelCheck.tooMany) liveErrors.labels = t("tunnelDetails.labelsTooMany");
    const valid = Object.keys(liveErrors).length === 0;

    /** 存檔；後端擋下的欄位錯誤也回傳，讓頁面跳到那一頁。/ Save; returns the backend's field errors so the page can jump to their tab. */
    const save = async (): Promise<TunnelFormErrors | null> => {
        if (!tunnelId || !dirty || !valid) return null;
        setIsSaving(true);
        try {
            if (labelsChanged) {
                const lr = await apiFetch(`/api/reverse/server/${tunnelId}/labels`, { method: "PUT", body: JSON.stringify({ labels: labelCheck.labels }) });
                const lb = await readJson<Record<string, unknown>>(lr);
                if (!lr.ok) {
                    const v = lb?.labels;
                    if (Array.isArray(v) && v[0]) {
                        const labelErrors = { labels: String(v[0]) };
                        setErrors(labelErrors);
                        return labelErrors;
                    }
                    showError(responseError(lr, lb, t("tunnelDetails.updateFailed")));
                    return null;
                }
                if (Object.keys(patch).length === 0) {
                    showSuccess(t("tunnelDetails.updated"));
                    onUpdate();
                    saved();
                    return null;
                }
            }
            const send = (extra: object = {}) => apiFetch(`/api/reverse/server/keys/${tunnelId}`, { method: "PATCH", body: JSON.stringify({ ...patch, ...extra }) });
            let res = await send();
            let body = await readJson<Record<string, unknown>>(res);
            // 換裝置金鑰、帳號有第二因素：先確認是你。/ A new device key with a second factor: confirm it's you first.
            const methods = needsReauth(res.status, body);
            if (methods) {
                const proof = await requestReauth(methods, t("tunnelDetails.keyReauth"));
                if (!proof) return null;
                res = await send({ reauth: proof });
                body = await readJson<Record<string, unknown>>(res);
            }
            if (res.ok) {
                showSuccess(t("tunnelDetails.updated"));
                onUpdate();
                saved();
                return null;
            }
            // 欄位錯誤 {field: [msg]}:重複的別名 / 公鑰翻成好懂的句子,其餘照後端文字顯示。
            // Field errors {field: [msg]}: duplicates get a friendly sentence, anything else is shown verbatim.
            const fieldErrors: TunnelFormErrors = {};
            for (const field of ["host_friendly_name", "key", "description"] as const) {
                const v = body?.[field];
                const msg = Array.isArray(v) ? String(v[0] ?? "") : typeof v === "string" ? v : "";
                if (!msg) continue;
                // 管理員的名單擋下的名稱：換成使用者的語言（名單只有伺服器知道）。/ A name the administrators' list
                // refuses, in the person's language (only the server knows the list).
                const refused = field === "host_friendly_name" ? serverNameErrorKey(msg) : null;
                fieldErrors[field] = msg.includes("already exists")
                    ? t(field === "key" ? "tunnelDetails.keyTaken" : "tunnelName.taken")
                    : refused ? t(refused) : msg;
            }
            if (Object.keys(fieldErrors).length) {
                setErrors(fieldErrors);
                return fieldErrors;
            }
            showError(responseError(res, body, t("tunnelDetails.updateFailed")));
            return null;
        } catch (e) {
            showError(e instanceof Error ? e.message : t("tunnelDetails.updateFailed"));
            return null;
        } finally {
            setIsSaving(false);
        }
    };

    return {
        state: { details, loading, form, labelsText, labels: labelCheck.labels, errors: { ...liveErrors, ...errors }, canEdit, canChangeKey, dirty, basicsDirty, keyChanged, valid, isSaving, reauthDialog },
        actions: { setField, setLabelsText, save },
    };
}
