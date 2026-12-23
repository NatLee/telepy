/**
 * 逐步精靈裡的「OpenWrt 路由器請用一行指令」與切換鈕：精靈的腳本要 bash、curl 和 systemd，原廠路由器都沒有。
 * 第 1 步還沒建立任何東西，按了就切換。第 4 步通道已經建好，而一行指令用的是它自己做的金鑰，接不上這一條：先問過，刪掉這條
 * 還沒有裝置連過的通道，再帶著同一個名稱切換（`created`）。裝置連上過就不該再出現（呼叫的人決定）。
 * "An OpenWrt router needs the one command", with the switch, inside the step-by-step wizard: its scripts want bash, curl
 * and systemd, which stock router firmware has none of. In step 1 nothing exists yet and the button just switches. In
 * step 4 the tunnel is there, and the one command makes a key of its own, so it cannot take this tunnel over: it asks,
 * deletes the tunnel no device has used, and switches with the same name (`created`). Not for a tunnel a device has
 * connected with (the caller decides).
 */
"use client";

import React, { useState } from "react";
import { Loader2, Terminal } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Callout } from "@/components/ui/callout";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { PlatformIcon } from "@/components/tunnels/DevicePlatform";
import { useI18n } from "@/lib/i18n";

export function RouterNote({ created, disabled, onSwitch }: { created?: { name: string }; disabled?: boolean; onSwitch: () => void | Promise<void> }) {
    const { t } = useI18n();
    const [asking, setAsking] = useState(false);
    const [busy, setBusy] = useState(false);
    const go = async () => {
        setBusy(true);
        try {
            await onSwitch();
        } finally {
            setBusy(false);
        }
    };
    return (
        <Callout icon={<PlatformIcon id="openwrt" size={22} />}>
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
                <p className="min-w-0 flex-1 basis-56">{t("wizard.router.note")}</p>
                <Button type="button" variant="outline" size="sm" className="h-auto min-h-8 max-w-full whitespace-normal" disabled={busy || disabled} onClick={() => (created ? setAsking(true) : void go())}>
                    {busy ? <Loader2 className="animate-spin" /> : <Terminal />} {t("platforms.switchCommand")}
                </Button>
            </div>
            {created && (
                <ConfirmDialog
                    isOpen={asking}
                    onClose={() => setAsking(false)}
                    onConfirm={() => void go()}
                    title={t("wizard.router.confirmTitle")}
                    message={t("wizard.router.confirmBody", { name: created.name })}
                    confirmText={t("wizard.router.confirm")}
                    isDestructive
                />
            )}
        </Callout>
    );
}
