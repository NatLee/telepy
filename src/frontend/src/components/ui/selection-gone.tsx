"use client";

/**
 * 選取裡有東西被拿掉時的說明（`hooks/useShownSelection`）：叫得出名字的列出來，叫不出的說幾個。沒有東西被拿掉就不畫。
 * 拿掉不是使用者自己做的，所以說明一出現（或多了一項）就捲到看得到的地方——長表單裡它可能在畫面外。
 * The notice for items taken off a selection (`hooks/useShownSelection`): names where they are known, a count where
 * they are not. Draws nothing when nothing was taken off. The person didn't do the removing, so the notice scrolls
 * into view when it appears (or grows): in a long form it may be off screen.
 */
import React, { useEffect, useRef } from "react";
import { Callout } from "@/components/ui/callout";
import { useI18n } from "@/lib/i18n";
import { goneSummary, type Gone } from "@/lib/shownSelection";

export function SelectionGone({ gone, className }: { gone: readonly Gone<unknown>[]; className?: string }) {
    const { t } = useI18n();
    const box = useRef<HTMLDivElement>(null);
    const count = gone.length;
    useEffect(() => {
        if (count > 0) box.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    }, [count]);
    if (count === 0) return null;
    const { names, unnamed } = goneSummary(gone);
    return (
        <Callout ref={box} tone="warning" role="status" className={className}>
            {names.length > 0 && <p className="[overflow-wrap:anywhere]">{t("ui.selectionGone.named", { names: names.join(", ") })}</p>}
            {unnamed > 0 && <p>{t("ui.selectionGone.count", { count: unnamed })}</p>}
        </Callout>
    );
}
