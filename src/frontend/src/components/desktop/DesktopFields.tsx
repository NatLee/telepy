"use client";

/**
 * 遠端桌面的三個設定：畫質、剪貼簿、聲音。連線前的右欄與連線中的「設定」面板用同一份，改的是帳號上的同一個值。
 * `hint={false}` = 面板裡不寫說明（那裡一眼要看得完）。
 * Three remote desktop settings: quality, clipboard, sound. The connect form's column and the Settings panel while
 * connected share them, and both change the same value on the account. `hint={false}` leaves the explanation out (the
 * panel has to be readable at a glance).
 */
import React from "react";
import { Field } from "@/components/ui/field";
import { Segmented } from "@/components/ui/segmented";
import { Switch } from "@/components/ui/switch";
import type { useDesktopPage } from "@/hooks/useDesktopPage";
import { CLIPBOARD_LABEL, CLIPBOARD_VALUES, clipboardAllowed, QUALITY_HINT, QUALITY_LABEL, QUALITY_VALUES, type ClipboardPolicy } from "@/lib/desktop";
import { useI18n } from "@/lib/i18n";
import type { TranslationKey } from "@/locales/en";

export type PageState = ReturnType<typeof useDesktopPage>["state"];
export type PageActions = ReturnType<typeof useDesktopPage>["actions"];

interface FieldProps {
    state: PageState;
    actions: PageActions;
    hint?: boolean;
}

const CLIPBOARD_HINT: Record<"guacd" | "rustdesk", Record<ClipboardPolicy, TranslationKey>> = {
    guacd: { both: "desktop.clipboard.hint.both", to_remote: "desktop.clipboard.hint.toRemote", off: "desktop.clipboard.hint.off" },
    rustdesk: { both: "desktop.clipboard.hint.rdBoth", to_remote: "desktop.clipboard.hint.rdToRemote", off: "desktop.clipboard.hint.off" },
};

export function QualityField({ state, actions, hint = true }: FieldProps) {
    const { t } = useI18n();
    const { quality, isRustDesk } = state;
    return (
        <Field label={t("desktop.field.quality")} hint={hint ? t(isRustDesk ? "desktop.rustdesk.qualityHint" : QUALITY_HINT[quality]) : undefined}>
            <Segmented options={QUALITY_VALUES.map((value) => ({ value, label: t(QUALITY_LABEL[value]) }))} value={quality} onChange={actions.setQuality} fullWidth size="sm" aria-label={t("desktop.field.quality")} />
        </Field>
    );
}

/**
 * 剪貼簿方向：每個人自己選（存在帳號上，偏好設定裡是同一個值），超過站台上限的選項關掉並說明（這一句不管有沒有說明都寫）。
 * The clipboard direction: the user's own (saved on the account, the same value as in Preferences); choices above the
 * site's limit are disabled and a line says why, with or without the other hints.
 */
export function ClipboardField({ state, actions, rustdesk, hint = true }: FieldProps & { rustdesk: boolean }) {
    const { t } = useI18n();
    const { clipboard } = state;
    const options = CLIPBOARD_VALUES.map((v) => ({ value: v, label: t(CLIPBOARD_LABEL[v]), disabled: !clipboardAllowed(v, clipboard.limit) }));
    const limited = clipboard.limit !== "both" ? t("desktop.clipboard.limited", { limit: t(CLIPBOARD_LABEL[clipboard.limit]) }) : "";
    const text = hint ? `${t(CLIPBOARD_HINT[rustdesk ? "rustdesk" : "guacd"][clipboard.effective])} ${limited}`.trim() : limited;
    return (
        <Field label={t("desktop.field.clipboard")} hint={text || undefined}>
            <Segmented options={options} value={clipboard.effective} onChange={(v) => void actions.setClipboard(v)} fullWidth size="sm" aria-label={t("desktop.field.clipboard")} />
        </Field>
    );
}

export function SoundField({ state, actions, rustdesk }: Omit<FieldProps, "hint"> & { rustdesk: boolean }) {
    const { t } = useI18n();
    return (
        <Field label={t("desktop.field.sound")} hint={t(rustdesk ? "desktop.sound.hintRd" : "desktop.sound.hintRdp")}>
            <Switch checked={state.audio} onCheckedChange={(on) => actions.setAudio(on)} size="sm">{state.audio ? t("desktop.sound.on") : t("desktop.sound.off")}</Switch>
        </Field>
    );
}
