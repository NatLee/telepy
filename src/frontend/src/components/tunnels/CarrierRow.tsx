"use client";

/**
 * 「連線方式」分頁裡的一列：裝置上的載體是哪一個、什麼版本、最近一次檢查的結果，和「檢查更新」按鈕（伺服器有比較新的
 * 就經目前的連線換上去；每天也會自動做，網站設定可以關）。
 * One row on the "How it connects" tab: which carrier the device runs, its version, the latest check, and "Check for
 * an update" (the server hands over a newer one over the current connection; also done daily unless the site setting
 * is off).
 */
import { Loader2, RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/button";
import type { DeviceInstallState } from "@/hooks/useDeviceInstall";
import { carrierLine } from "@/lib/deviceInstall";
import { useI18n } from "@/lib/i18n";
import { formatRelativeTime } from "@/lib/relativeTime";
import { cn } from "@/lib/utils";

export function CarrierRow({ d }: { d: DeviceInstallState }) {
    const { t, locale } = useI18n();
    const v = d.view;
    if (!v) return null;
    const line = carrierLine(v.carrier);
    const checked = v.carrier_checked_at ? formatRelativeTime(v.carrier_checked_at, locale) : null;
    return (
        <div className="flex flex-wrap items-start gap-x-4 gap-y-2 border-t border-border pt-3 text-sm">
            <div className="min-w-0 flex-[1_1_16rem] space-y-0.5">
                <p className="font-medium text-foreground">
                    {t("join.facts.carrier")}
                    {line.what && <span className="ml-2 font-normal text-muted-foreground">{t(line.what.key, line.what.vars)}</span>}
                </p>
                <p className={cn("text-xs", line.tone === "ok" ? "text-success" : line.tone === "warn" ? "text-warning" : "text-muted-foreground")}>
                    {t(line.result.key, line.result.vars)}
                    {checked && <span className="text-muted-foreground"> · {t("deviceInstall.carrier.checked", { when: checked })}</span>}
                </p>
            </div>
            <Button type="button" size="sm" variant="outline" className="ml-auto" onClick={() => void d.updateCarrier()} disabled={!v.online || d.carrierBusy || d.renaming}>
                {d.carrierBusy ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />}
                {t("deviceInstall.carrier.check")}
            </Button>
        </div>
    );
}
