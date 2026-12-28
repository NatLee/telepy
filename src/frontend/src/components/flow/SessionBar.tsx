/**
 * 連線後工具列的共用零件（終端機頁與遠端桌面頁）：兩頁的順序一樣 —— 左邊是「在哪台、用什麼連、多久多快」，中間是看什麼與
 * 工具，然後一顆寫著「設定」的按鈕，最後是說明、全螢幕、結束。設定只有這一顆按鈕：以前散在四五個沒有字的圖示裡。
 * The shared pieces of the toolbar once connected (terminal and remote desktop pages). Both read in the same order: which
 * device, how, how long and how fast on the left; then what you look at and the tools; one button that says Settings;
 * then help, full screen and the way out. Settings are behind that one button only: they used to be spread over four or
 * five icons without a word.
 */
import React from "react";
import { SlidersHorizontal } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

/** 工具列的按鈕：手機上邊距小一點。/ A toolbar button: tighter on phones. */
export const TOOL = "max-sm:has-[>svg]:px-1.5";
/** 按鈕的字：看卡片夠不夠寬（不是看視窗：側欄旁、字級放大時卡片窄得多）。/ A button's words show when the card (not the window) is wide enough. */
export const TOOL_LABEL = "hidden @min-[69rem]:inline";

/** 在哪台：狀態點、名稱、後面一段灰字（協定與埠、帳號、經由哪台）。放不下時名稱截斷，全名在 title。/ Which device: dot, name, then a grey detail; a long name is cut and its title has all of it. */
export function SessionName({ dot, name, detail, title, className }: { dot: React.ReactNode; name: string; detail?: React.ReactNode; title?: string; className?: string }) {
    return (
        <span className={cn("flex min-w-0 items-center gap-2", className)} title={title ?? name}>
            {dot}
            <span className="min-w-0 truncate text-sm text-foreground">{name}</span>
            {detail && <span className="shrink-0 text-xs @max-sm:hidden text-muted-foreground">{detail}</span>}
        </span>
    );
}

/** 「設定」：有字；只有很窄的手機（或放大的字級）剩圖示。`marked` = 有改過預設的東西。可以當 Radix 觸發鈕的 `asChild`。/ Settings, with its word (only a very narrow phone, or a large display size, leaves the icon alone); `marked` = something differs from the default. Works as a Radix trigger's `asChild`. */
export function SettingsButton({ marked = false, className, ...rest }: { marked?: boolean } & React.ComponentProps<typeof Button>) {
    const { t } = useI18n();
    return (
        <Button size="sm" variant="outline" data-settings-button title={t("connect.settings")} className={cn(TOOL, "relative", className)} {...rest}>
            <SlidersHorizontal size={15} aria-hidden /> <span className="@max-xs:sr-only">{t("connect.settings")}</span>
            {marked && <span className="absolute -top-0.5 -right-0.5 size-2 rounded-full bg-primary ring-2 ring-card" aria-hidden />}
        </Button>
    );
}
