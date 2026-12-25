/**
 * 釘選按鈕（每個人自己的）與標籤小方塊（大家共用；點一下就用 `label:x` 篩選列表）。列表的列與卡片只在已釘選時放這顆
 * （點了取消）；還沒釘選的在「更多」選單裡釘——正式環境上沒有人釘選過，每一列卻都留著一個圖釘的位置。
 * The pin toggle (per user) and label chips (shared; clicking one filters the list by `label:x`). A list row and a
 * card show the pin only when the tunnel is pinned (a click unpins); an unpinned one is pinned from the "More" menu —
 * nobody had pinned anything in production, yet every row kept room for a pin.
 */
import React from "react";
import { Pin, Tag } from "lucide-react";
import { cn } from "@/lib/utils";
import { useI18n } from "@/lib/i18n";
import { quiet, type RowVariant } from "@/components/tunnels/quiet";

export function PinButton({ pinned, onToggle, className }: { pinned: boolean; onToggle?: () => void; className?: string }) {
    const { t } = useI18n();
    if (!onToggle) return null;
    const label = pinned ? t("tunnels.unpin") : t("tunnels.pin");
    return (
        <button
            type="button"
            onClick={onToggle}
            aria-pressed={pinned}
            aria-label={label}
            title={label}
            className={cn(
                "grid size-6 shrink-0 place-items-center rounded-md transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/60",
                pinned ? "text-primary hover:bg-primary/10" : "text-muted-foreground/50 hover:bg-muted hover:text-foreground",
                className
            )}
        >
            <Pin size={14} className={pinned ? "fill-current" : undefined} />
        </button>
    );
}

export function TunnelLabels({ labels, onLabel, variant = "chip", className }: { labels?: string[]; onLabel?: (label: string) => void; variant?: RowVariant; className?: string }) {
    const { t } = useI18n();
    if (!labels || labels.length === 0) return null;
    return (
        <span className={cn("inline-flex flex-wrap items-center", variant === "text" ? "gap-x-2" : "gap-1", className)}>
            {labels.map((l) => (
                <button
                    key={l}
                    type="button"
                    onClick={onLabel ? () => onLabel(l) : undefined}
                    disabled={!onLabel}
                    // 沒有點擊動作（例如金鑰群組的標籤）就不說「顯示標了…的通道」。/ No "Show tunnels labelled …" when it does nothing.
                    title={onLabel ? t("tunnels.filterByLabel", { label: l }) : undefined}
                    className={
                        variant === "text"
                            ? quiet("muted", "disabled:pointer-events-none")
                            : "inline-flex items-center gap-1 rounded-sm border border-border bg-surface px-1.5 py-px text-[0.75rem] text-foreground/75 transition-colors hover:border-foreground/30 hover:text-foreground disabled:pointer-events-none [&>svg]:size-3"
                    }
                >
                    <Tag aria-hidden /> {l}
                </button>
            ))}
        </span>
    );
}
